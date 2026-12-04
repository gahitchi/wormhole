// SPDX-License-Identifier: GPL-3.0-only
//! Process-wide backpressure for the production local compiler paths.
//! Each session retains its own ordering lock; compilation across sessions
//! is concurrent only within this bounded admission budget.
use std::{io::{Read,Write},process::{Command,Stdio},sync::{Condvar,Mutex,OnceLock},time::Duration};

struct State{active:usize,waiting:usize}
struct Gate{limit:usize,queue_limit:usize,state:Mutex<State>,changed:Condvar}
impl Gate{
    fn new(limit:usize,queue_limit:usize)->Self{
        Self{limit,queue_limit,state:Mutex::new(State{active:0,waiting:0}),changed:Condvar::new()}
    }
    fn acquire(&self,timeout:Duration)->Result<Permit<'_>,String>{
        let mut state=self.state.lock().map_err(|_|"compiler scheduler poisoned")?;
        if state.active>=self.limit{
            if state.waiting>=self.queue_limit{return Err("compiler queue capacity".into());}
            state.waiting+=1;
            let (mut next,_)=self.changed.wait_timeout_while(state,timeout,|s|s.active>=self.limit)
                .map_err(|_|"compiler scheduler poisoned")?;
            next.waiting-=1;
            state=next;
            if state.active>=self.limit{return Err("compiler queue deadline".into());}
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
pub(crate) fn acquire()->Result<Permit<'static>,String>{
    static GATE:OnceLock<Gate>=OnceLock::new();
    let gate=GATE.get_or_init(||{
        let limit=std::env::var("WORMHOLE_NATIVE_COMPILER_JOBS").ok()
            .and_then(|v|v.parse::<usize>().ok()).filter(|n|(1..=8).contains(n)).unwrap_or(2);
        Gate::new(limit,8)
    });
    gate.acquire(Duration::from_secs(300))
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
