// SPDX-License-Identifier: GPL-3.0-only
//! Process-wide backpressure for the production local compiler paths.
//! Each session retains its own ordering lock; compilation across sessions
//! is concurrent only within this bounded admission budget.
use std::{io::{Read,Write},process::{Command,Stdio},sync::{Condvar,Mutex,OnceLock},time::{Duration,Instant}};

struct State{active:usize,waiting:usize}
struct Gate{limit:usize,queue_limit:usize,state:Mutex<State>,changed:Condvar}
impl Gate{
    fn new(limit:usize,queue_limit:usize)->Self{
        Self{limit,queue_limit,state:Mutex::new(State{active:0,waiting:0}),changed:Condvar::new()}
    }
    #[cfg(test)]
    fn acquire(&self,timeout:Duration)->Result<Permit<'_>,String>{
        self.acquire_with(timeout,|_|true)
    }
    fn acquire_with(&self,timeout:Duration,can_start:impl Fn(usize)->bool)->Result<Permit<'_>,String>{
        let started=Instant::now();
        let mut state=self.state.lock().map_err(|_|"compiler scheduler poisoned")?;
        let ready=|state:&State|state.active<self.limit&&can_start(state.active+1);
        if !ready(&state){
            if state.waiting>=self.queue_limit{return Err("compiler queue capacity".into());}
            state.waiting+=1;
            loop{
                let remaining=timeout.saturating_sub(started.elapsed());
                if remaining.is_zero(){
                    state.waiting-=1;
                    return Err("compiler capacity or RAM admission deadline".into());
                }
                // A permit release notifies waiters; external RAM pressure
                // has no notifier, so recheck it at bounded intervals.
                let (next,_)=self.changed.wait_timeout(state,remaining.min(Duration::from_millis(250)))
                    .map_err(|_|"compiler scheduler poisoned")?;
                state=next;
                if ready(&state){state.waiting-=1;break;}
            }
        }
        state.active+=1;
        Ok(Permit{gate:self})
    }
}
pub(crate) struct Permit<'a>{gate:&'a Gate}
impl Drop for Permit<'_>{
    fn drop(&mut self){
        let mut state=self.gate.state.lock().unwrap_or_else(|e|e.into_inner());
        state.active-=1;
        self.gate.changed.notify_one();
    }
}
const MIB:u64=1024*1024;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
struct MemoryPolicy{per_job:u64,reserve:u64}
impl MemoryPolicy{
    fn parse(job:Option<&str>,reserve:Option<&str>)->Result<Self,String>{
        let number=|text:&str,max:u64|text.parse::<u64>().ok()
            .filter(|n|*n<=max).ok_or_else(||"invalid compiler RAM admission configuration".to_string());
        let per_job=match job{Some(v)=>number(v,4096)?,None=>0};
        let reserve=match reserve{Some(v)=>number(v,8192)?,None=>1536};
        Ok(Self{per_job:per_job*MIB,reserve:reserve*MIB})
    }
    fn required(self,jobs:usize)->Option<u64>{self.per_job.checked_mul(jobs as u64)}
    fn admits(self,jobs:usize)->bool{
        if self.per_job==0{return true;}
        self.required(jobs).is_some_and(|additional|
            crate::host_pressure::allows(Some(self.reserve),additional))
    }
}
pub(crate) fn acquire()->Result<Permit<'static>,String>{
    static GATE:OnceLock<Result<(Gate,MemoryPolicy),String>>=OnceLock::new();
    let config=GATE.get_or_init(||{
        let limit=std::env::var("WORMHOLE_NATIVE_COMPILER_JOBS").ok()
            .and_then(|v|v.parse::<usize>().ok()).filter(|n|(1..=8).contains(n)).unwrap_or(2);
        let read=|name|match std::env::var(name){
            Ok(v)=>Ok(Some(v)),Err(std::env::VarError::NotPresent)=>Ok(None),
            Err(_)=>Err("invalid compiler RAM environment".to_string()),
        };
        let job=read("WORMHOLE_NATIVE_COMPILER_RAM_MIB")?;
        let reserve=read("WORMHOLE_NATIVE_HOST_RESERVE_MIB")?;
        let policy=MemoryPolicy::parse(job.as_deref(),reserve.as_deref())?;
        if policy.per_job!=0{
            println!("CORE COMPILER_RAM_ADMISSION jobs={limit} per_job={} reserve={}",policy.per_job,policy.reserve);
        }
        Ok((Gate::new(limit,8),policy))
    });
    let (gate,policy)=config.as_ref().map_err(|e|e.clone())?;
    gate.acquire_with(Duration::from_secs(300),|jobs|policy.admits(jobs))
}
/// The command must be a watchdog-supervised local compiler that consumes
/// its complete input before emitting a response. Both compiler paths use
/// GNU timeout so an uncooperative child cannot indefinitely hold a slot.
pub(crate) fn bounded_process(mut command:Command,input:&[u8],limit:usize)->Result<Vec<u8>,String>{
    let mut child=command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit())
        .spawn().map_err(|e|format!("compiler spawn: {e}"))?;
    let result=(||->Result<Vec<u8>,String>{
        let mut stdin=child.stdin.take().ok_or("compiler stdin")?;
        stdin.write_all(input).map_err(|e|e.to_string())?;
        drop(stdin);
        let mut output=Vec::new();
        child.stdout.take().ok_or("compiler stdout")?.take((limit+1) as u64)
            .read_to_end(&mut output).map_err(|e|e.to_string())?;
        if output.len()>limit{return Err("compiler output budget".into());}
        let status=child.wait().map_err(|e|e.to_string())?;
        if !status.success(){return Err(format!("compiler failed: {status}"));}
        Ok(output)
    })();
    if result.is_err(){
        drop(child.stdin.take());drop(child.stdout.take());let _=child.wait();
    }
    result
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn capacity_and_release(){
        let gate=Gate::new(2,0);
        let one=gate.acquire(Duration::ZERO).unwrap();
        let two=gate.acquire(Duration::ZERO).unwrap();
        assert!(gate.acquire(Duration::ZERO).is_err());
        drop(one);let three=gate.acquire(Duration::ZERO).unwrap();
        assert!(gate.acquire(Duration::ZERO).is_err());
        drop(two);drop(three);
        assert_eq!(gate.state.lock().unwrap().active,0);
    }
    #[test]fn timeout_does_not_leak_waiter(){
        let gate=Gate::new(1,1);
        let active=gate.acquire(Duration::ZERO).unwrap();
        assert!(gate.acquire(Duration::ZERO).is_err());
        assert_eq!(gate.state.lock().unwrap().waiting,0);
        drop(active);assert!(gate.acquire(Duration::ZERO).is_ok());
    }
    #[test]fn memory_budget_reduces_concurrency_and_releases_waiters(){
        let gate=Gate::new(4,2);
        let policy=MemoryPolicy::parse(Some("512"),Some("1536")).unwrap();
        let available=2048*MIB;
        let fits=|jobs|policy.required(jobs).is_some_and(|n|
            crate::host_pressure::fits(Some(available),Some(policy.reserve),n));
        let one=gate.acquire_with(Duration::ZERO,fits).unwrap();
        assert!(gate.acquire_with(Duration::ZERO,fits).is_err());
        assert_eq!(gate.state.lock().unwrap().waiting,0);
        drop(one);
        assert!(gate.acquire_with(Duration::ZERO,fits).is_ok());
        assert!(gate.acquire_with(Duration::ZERO,|_|false).is_err());
        assert_eq!(gate.state.lock().unwrap().active,0);
        assert_eq!(gate.state.lock().unwrap().waiting,0);
    }
    #[test]fn external_ram_recovery_is_observed_without_permit_notification(){
        use std::sync::atomic::{AtomicUsize,Ordering};
        let gate=Gate::new(2,1);
        let observations=AtomicUsize::new(0);
        // No other permit is active and nobody notifies the Condvar.
        let permit=gate.acquire_with(Duration::from_secs(2),|_|observations.fetch_add(1,Ordering::SeqCst)>=1).unwrap();
        assert!(observations.load(Ordering::SeqCst)>=2);
        drop(permit);
        assert_eq!(gate.state.lock().unwrap().waiting,0);
    }
    #[test]fn memory_policy_bounds(){
        assert_eq!(MemoryPolicy::parse(None,None).unwrap(),MemoryPolicy{per_job:0,reserve:1536*MIB});
        assert!(MemoryPolicy::parse(Some("0"),None).unwrap().admits(8));
        assert_eq!(MemoryPolicy::parse(Some("512"),Some("1536")).unwrap().required(2),Some(1024*MIB));
        for value in ["-1","4097","not-a-number"]{assert!(MemoryPolicy::parse(Some(value),None).is_err());}
        assert!(MemoryPolicy::parse(Some("1"),Some("8193")).is_err());
    }
    #[test]fn waiting_compiler_receives_released_slot(){
        let gate=Gate::new(1,1);
        let active=gate.acquire(Duration::ZERO).unwrap();
        std::thread::scope(|scope|{
            let task=scope.spawn(||gate.acquire(Duration::from_secs(2)).is_ok());
            drop(active);
            assert!(task.join().unwrap());
        });
    }
}
