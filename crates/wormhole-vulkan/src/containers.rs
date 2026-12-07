// SPDX-License-Identifier: GPL-3.0-only
//! Checked DXBC directory and native compute metadata. No ISA execution.
//! Preserve the full bytes as registry identity, including unknown parts.
const MAX_PARTS:usize=4096;
fn word(data:&[u8],at:usize)->Result<usize,String>{
    let bytes=data.get(at..at.checked_add(4).ok_or("offset overflow")?).ok_or("truncated field")?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}
fn end(start:usize,size:usize,limit:usize)->Result<usize,String>{
    start.checked_add(size).filter(|&n|n<=limit).ok_or("extent out of range".into())
}
fn disjoint(spans:&mut [(usize,usize)])->Result<(),String>{
    spans.sort_unstable();
    if spans.windows(2).any(|p|p[0].1>p[1].0){return Err("overlapping sections".into());}
    Ok(())
}
#[derive(Clone,Copy,Debug)]
struct Part<'a>{tag:[u8;4],body:&'a [u8]}
fn parts(data:&[u8])->Result<Vec<Part<'_>>,String>{
    if data.len()<32||!data.starts_with(b"DXBC")||word(data,20)?!=1||word(data,24)?!=data.len(){return Err("invalid DXBC envelope".into());}
    let count=word(data,28)?;
    if count==0||count>MAX_PARTS{return Err("DXBC part count".into());}
    let floor=end(32,count*4,data.len())?;
    let mut spans=Vec::with_capacity(count);
    let mut native=false;
    let mut root=false;
    let mut result=Vec::with_capacity(count);
    for i in 0..count{
        let at=word(data,32+4*i)?;
        if at<floor{return Err("DXBC part overlaps directory".into());}
        let body=end(at,8,data.len())?;
        let limit=end(body,word(data,at+4)?,data.len())?;
        spans.push((at,limit));
        result.push(Part{tag:data[at..at+4].try_into().unwrap(),body:&data[body..limit]});
        if &data[at..at+4]==b"RTS0"{
            if root{return Err("duplicate root signature part".into());}
            root=true;crate::rootsig::parse(&data[body..limit])?;
        }
        if &data[at..at+4]==b"FSPX"||(&data[at..at+4]==b"ACCC"&&data[body..limit].starts_with(b"FSPX")){
            if native{return Err("duplicate native program part".into());}
            native=true;validate_fspx(&data[body..limit])?;
        }
    }
    disjoint(&mut spans)?;
    Ok(result)
}
pub(crate) fn validate_dxbc(data:&[u8])->Result<(),String>{parts(data).map(|_|())}
pub(crate) fn root_signature(data:&[u8])->Result<crate::rootsig::Signature,String>{
    let p=parts(data)?;crate::rootsig::parse(single(&p,*b"RTS0")?)
}
#[derive(Debug)]
pub struct Fspx<'a>{pub code:&'a [u8],pub config:Option<[u32;7]>}
fn validate_fspx(data:&[u8])->Result<(),String>{parse_fspx(data).map(|_|())}
pub fn parse_fspx(data:&[u8])->Result<Fspx<'_>,String>{
    if data.len()<16||!data.starts_with(b"FSPX")||word(data,4)?!=1||word(data,12)?!=data.len(){return Err("invalid FSPX envelope".into());}
    let count=word(data,8)?;
    if count==0||count>MAX_PARTS{return Err("FSPX section count".into());}
    let floor=end(16,count*16,data.len())?;
    let mut spans=Vec::with_capacity(count);
    let mut code=None;let mut config=None;
    for i in 0..count{
        let at=16+i*16;let kind=word(data,at)?;let start=word(data,at+4)?;let len=word(data,at+8)?;
        let limit=end(start,len,data.len())?;
        if len!=0{if start<floor{return Err("FSPX section overlaps directory".into());}spans.push((start,limit));}
        match kind{
            0=>{
                if config.is_some()||len<28{return Err("invalid FSPX configuration".into());}
                let mut words=[0;7];
                for (i,w) in words.iter_mut().enumerate(){*w=word(data,start+4*i)? as u32;}
                config=Some(words);
            },
            6=>{if code.is_some()||len==0||len%4!=0{return Err("invalid FSPX code".into());}code=Some(&data[start..limit]);},
            _=>{}
        }
    }
    disjoint(&mut spans)?;
    Ok(Fspx{code:code.ok_or("missing FSPX code")?,config})
}
#[derive(Debug)]
pub struct Compute<'a>{
    pub native:Fspx<'a>,pub threads:[u32;3],pub waves:Option<(u32,u32)>,
}
/// Dispatch-state fields cross-checked against upstream FSPX format notes.
/// Preserve the complete raw register words; no guessed descriptor mapping.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ComputeState{pub threads:[u32;3],pub wave:u32,pub rsrc1:u32,pub rsrc2:u32}
impl ComputeState{
    pub fn from_config(w:[u32;7])->Result<Self,String>{
        let threads=[w[3]&0xffff,w[3]>>16,w[4]&0xffff];
        if threads.iter().try_fold(1u32,|a,&n|a.checked_mul(n)).filter(|&n|n>0&&n<=1024).is_none(){return Err("invalid FSPX state workgroup".into());}
        Ok(Self{threads,wave:if w[4]&(1<<20)!=0{32}else{64},rsrc1:w[5],rsrc2:w[6]})
    }
}
fn single<'a>(parts:&[Part<'a>],tag:[u8;4])->Result<&'a [u8],String>{
    let mut it=parts.iter().filter(|p|p.tag==tag);
    let body=it.next().ok_or("missing required shader part")?.body;
    if it.next().is_some(){return Err("duplicate shader part".into());}
    Ok(body)
}
/// Only a single FSPX compute program with explicit PSV0 thread metadata.
/// Unknown native variants or missing stage metadata are not guessed.
pub fn compute_container(data:&[u8])->Result<Compute<'_>,String>{
    // Slot 67 supplies the native state and code directly, without PSV0.
    if data.starts_with(b"FSPX"){
        let native=parse_fspx(data)?;
        let state=ComputeState::from_config(native.config.ok_or("bare FSPX missing dispatch state")?)?;
        return Ok(Compute{native,threads:state.threads,waves:Some((state.wave,state.wave))});
    }
    let parts=parts(data)?;
    let psv=single(&parts,*b"PSV0")?;
    let size=word(psv,0)?;
    let runtime=&psv[4..end(4,size,psv.len())?];
    if runtime.len()<48||runtime[24]!=5{return Err("missing PSV0 compute runtime metadata".into());}
    let threads=[word(runtime,36)? as u32,word(runtime,40)? as u32,word(runtime,44)? as u32];
    let group=threads.iter().try_fold(1u32,|a,&b|a.checked_mul(b)).ok_or("thread count overflow")?;
    if group==0||group>1024{return Err("invalid compute workgroup".into());}
    let min=word(runtime,16)? as u32;let max=word(runtime,20)? as u32;
    if min>max{return Err("invalid PSV0 wave bounds".into());}
    let waves=if min==0&&(max==0||max==u32::MAX){None}else{Some((min,max))};
    // Real native DXBC uses ACCC; retain FSPX only as the legacy fixture tag.
    let mut native=parts.iter().filter(|p|p.tag==*b"ACCC"||p.tag==*b"FSPX");
    let part=native.next().ok_or("missing FSPX native part")?;
    if native.next().is_some(){return Err("ambiguous native compute part".into());}
    let native=parse_fspx(part.body)?;
    if part.tag==*b"ACCC"&&native.config.is_none(){return Err("ACCC dispatch state missing".into());}
    if let Some(config)=native.config{
        let state=ComputeState::from_config(config)?;
        if state.threads!=threads||waves.is_some_and(|(lo,hi)|state.wave<lo||state.wave>hi){
            return Err("FSPX dispatch state conflicts with PSV0".into());
        }
    }
    Ok(Compute{native,threads,waves})
}
/// XDAT must be a single native compute DXIL program container. Wave
/// selection is only accepted when independently explicit in PSV0.
pub(crate) fn xdat_compute_profile(data:&[u8])->Result<(),String>{
    let p=parts(data)?;
    if p.iter().any(|x|x.tag==*b"ACCC"||x.tag==*b"FSPX"){return Err("ambiguous native container".into());}
    let dxil=single(&p,*b"DXIL")?;
    if word(dxil,0)?>>16!=5||dxil.get(8..12)!=Some(b"DXIL")||dxil.get(24..28)!=Some(b"XDAT"){
        return Err("not an XDAT compute program".into());
    }
    let psv=single(&p,*b"PSV0")?;
    let runtime=&psv[4..end(4,word(psv,0)?,psv.len())?];
    if runtime.len()<48||runtime[24]!=5||[word(runtime,36)?,word(runtime,40)?,word(runtime,44)?]!=[64,1,1]||
        word(runtime,16)?!=64||word(runtime,20)?!=64{return Err("XDAT runtime ABI requires explicit wave64 and 64x1x1".into());}
    Ok(())
}
// Compact console compute descriptor tables are independently described
// by FSSM user-data/used-resource rows and by the PSV0 resource list.
// The logical RTS0 range registers are not the physical slot identities.
// Only bounded, single-program layout-6 compute image/CBV tables at s4
// are implemented here. No register or byte offset is inferred from a hash.
#[derive(Debug)]
pub(crate) struct PhysicalComputeBindings {
    users:Vec<[u32;5]>,used:Vec<[u32;5]>,psv:Vec<[u32;4]>,
}
fn quad(data:&[u8],at:usize)->Result<usize,String>{
    let bytes=data.get(at..at.checked_add(8).ok_or("offset overflow")?).ok_or("truncated qword")?;
    usize::try_from(u64::from_le_bytes(bytes.try_into().unwrap())).map_err(|_|"qword overflow".into())
}
fn physical_rows(data:&[u8],off:usize,count:usize)->Result<(usize,Vec<[u32;5]>),String>{
    let n=word(data,count)?;
    if n>128{return Err("FSSM binding record budget".into());}
    if n==0{return Ok((0,vec![]));}
    let start=quad(data,off)?;
    if start<0xf0||start%4!=0{return Err("invalid FSSM binding region".into());}
    let start=start.checked_add(16).ok_or("FSSM binding offset overflow")?;
    let limit=end(start,n*20,data.len())?;
    let mut rows=Vec::with_capacity(n);
    for row in data[start..limit].chunks_exact(20){
        let mut v=[0;5];for (i,d) in v.iter_mut().enumerate(){*d=word(row,i*4)? as u32;}
        rows.push(v);
    }
    Ok((start,rows))
}
fn native_program(dxil:&[u8],stage:usize)->Result<Vec<u8>,String>{
    use miniz_oxide::inflate::{core::{decompress,DecompressorOxide,inflate_flags::*},TINFLStatus};
    if word(dxil,0)?>>16!=stage||word(dxil,4)?.checked_mul(4)!=Some(dxil.len())||
        dxil.get(8..12)!=Some(b"DXIL")||dxil.get(24..28)!=Some(b"XDAT"){
        return Err("not an XDAT compute program".into());
    }
    let count=word(dxil,28)?;
    if !(1..=128).contains(&count){return Err("XDAT directory budget".into());}
    let floor=end(36,count*12,dxil.len())?;
    let mut spans=Vec::with_capacity(count);let mut payload=None;
    for i in 0..count{
        let at=36+12*i;let tag=word(dxil,at)?;
        let start=word(dxil,at+4)?;let size=word(dxil,at+8)?;
        let limit=end(start,size,dxil.len())?;
        if start<floor||size==0{return Err("invalid XDAT section".into());}
        spans.push((start,limit));
        if tag==13{
            if payload.replace(&dxil[start..limit]).is_some(){return Err("ambiguous XDAT compute variants".into());}
        }
    }
    disjoint(&mut spans)?;
    let payload=payload.ok_or("missing XDAT executable section")?;
    if payload.get(..4)!=Some(b"XBCH")||word(payload,4)?!=3{return Err("unsupported XBCH encoding".into());}
    let compressed=quad(payload,8)?;let expected=quad(payload,16)?;
    if !(256..=4*1024*1024).contains(&expected)||compressed==0||
        end(24,compressed,payload.len())?!=payload.len(){return Err("XBCH extent or budget".into());}
    let mut output=vec![0u8;expected+1];
    let (status,read,written)=decompress(&mut DecompressorOxide::new(),&payload[24..],&mut output,0,
        TINFL_FLAG_PARSE_ZLIB_HEADER|TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF);
    if status!=TINFLStatus::Done||read!=compressed||written!=expected{return Err("XBCH exact decompression failed".into());}
    output.truncate(expected);Ok(output)
}
/// PSV0 omits the resource stride and table entirely when count is zero.
/// Graphics stages may have no resources. Compute's existing admission
/// contract still requires at least one independently described resource.
fn psv_resources(psv:&[u8],stage:u8)->Result<Vec<[u32;4]>,String>{
    let runtime=word(psv,0)?;
    let at=end(4,runtime,psv.len())?;
    if runtime<48||psv.get(28)!=Some(&stage){return Err("invalid stage PSV runtime".into());}
    let n=word(psv,at)?;
    if n>128||(n==0&&stage==5){return Err(format!("PSV resource budget stage={stage} count={n}"));}
    if n==0{return Ok(Vec::new());}
    let stride=word(psv,at+4)?;
    if !(16..=64).contains(&stride)||stride%4!=0{return Err("PSV resource stride".into());}
    let start=end(at,8,psv.len())?;
    let rows=&psv[start..end(start,n*stride,psv.len())?];
    let mut resources=Vec::with_capacity(n);
    for row in rows.chunks_exact(stride){
        let mut v=[0;4];for (i,d) in v.iter_mut().enumerate(){*d=word(row,i*4)? as u32;}
        if v[2]>v[3]{return Err("invalid PSV register span".into());}
        resources.push(v);
    }
    Ok(resources)
}
impl PhysicalComputeBindings{
    pub(crate) fn parse(shader:&[u8])->Result<Self,String>{
        Self::parse_stage(shader,5,11)
    }
    fn parse_stage(shader:&[u8],stage:u8,slot:usize)->Result<Self,String>{
        let p=parts(shader)?;
        if p.iter().any(|v|matches!(&v.tag,b"RTS0"|b"ACCC"|b"FSPX")){
            return Err("ambiguous compute metadata container".into());
        }
        let resources=psv_resources(single(&p,*b"PSV0")?,stage)?;
        let program=native_program(single(&p,*b"DXIL")?,stage as usize)?;
        if program.get(..8)!=Some(b"FSSM\x01\x01\0\0")||quad(&program,8)?!=program.len()-16||
            quad(&program,16)?!=6{return Err("unsupported FSSM binding envelope".into());}
        // The requested stage must be the sole executable descriptor.
        for i in 0..12{
            let v=program.get(24+8*i..32+8*i).ok_or("truncated FSSM stage directory")?;
            let value=u64::from_le_bytes(v.try_into().unwrap());
            if (i==slot&&value==0xdead_beef_dead_beef)||(i!=slot&&value!=0xdead_beef_dead_beef){
                return Err("ambiguous FSSM compute stage".into());
            }
        }
        let desc=quad(&program,24+8*slot)?.checked_add(16).ok_or("FSSM stage offset")?;
        if desc<120||end(desc,112,program.len()).is_err(){return Err("invalid FSSM stage descriptor".into());}
        let code=quad(&program,desc)?.checked_add(16).ok_or("FSSM code offset")?;
        let code_size=quad(&program,desc+8)?;
        let code_end=end(code,code_size,program.len())?;
        if code<desc+112+16||code_size==0||code_size%4!=0{return Err("invalid FSSM executable region".into());}
        let (ua,users)=physical_rows(&program,0xe8,0xf8)?;
        let (ra,used)=physical_rows(&program,0xf0,0xfc)?;
        // Empty PSV and used-resource tables must independently agree.
        // An empty user-data list is allowed only for a resource-free
        // graphics stage. Retain all nonempty user rows for pair checks.
        if (stage==5&&(users.is_empty()||used.is_empty()))||
            resources.is_empty()!=used.is_empty()||(!used.is_empty()&&users.is_empty()){
            return Err(format!("inconsistent FSSM resource evidence stage={stage} psv={} users={} used={}",resources.len(),users.len(),used.len()));
        }
        let mut occupied=vec![(desc,desc+112),(code-16,code_end)];
        if !users.is_empty(){occupied.push((ua,ua+users.len()*20));}
        if !used.is_empty(){occupied.push((ra,ra+used.len()*20));}
        disjoint(&mut occupied)?;
        Ok(Self{users,used,psv:resources})
    }
    /// Corroborate the observed singleton inline root constant encoding.
    /// The zero in these records is an inline ordinal, not table byte zero.
    /// Other inline encodings/word counts remain unsupported; this does not
    /// establish a Vulkan UBO layout or authorize a dispatch.
    pub(crate) fn inline_constant_parameter(&self,sig:&crate::rootsig::Signature,
        space:u32,register:u32)->Option<usize>{
        use crate::rootsig::{BindingLocation,RegisterClass};
        if sig.flags!=0||crate::rootsig::retained_root_cost(sig).is_err(){return None;}
        let Some(BindingLocation::Constants{parameter,words:1})=
            sig.resolve_register(RegisterClass::Cbv,space,register,0).ok()? else{return None;};
        if sig.parameters.get(parameter)?.visibility!=0{return None;}
        // No claim about the ordinal mapping of multiple inline parameters.
        if sig.parameters.iter().filter(|p|matches!(&p.binding,crate::rootsig::Binding::Constants{..})).count()!=1{return None;}
        let users:Vec<_>=self.users.iter().filter(|v|v[0]==0&&v[3]==register).collect();
        let used:Vec<_>=self.used.iter().filter(|v|v[0]==2&&v[2]==register).collect();
        let psv:Vec<_>=self.psv.iter().filter(|v|v[0]==2&&v[2]<=register&&register<=v[3]).collect();
        if users.len()!=1||*users[0]!=[0,0,1,register,0x105]||
           used.len()!=1||*used[0]!=[2,0,register,0,0x10504]||
           psv.len()!=1||*psv[0]!=[2,space,register,register]{return None;}
        Some(parameter)
    }
    /// Require agreement of the original user-data table, used-resource table
    /// and PSV0. Only typed images and constant buffers in table zero (s4).
    pub(crate) fn corroborates(&self,kind:u32,space:u32,register:u32,byte_offset:u32)->bool{
        if byte_offset%32!=0||byte_offset/32>=32{return false;}
        let dword=byte_offset/4;
        let users:Vec<_>=self.users.iter().filter(|v|v[0]==3&&v[1]==dword&&v[4]&255==4).collect();
        if users.len()!=1||*users[0]!=[3,dword,1,register,4]{return false;}
        let used:Vec<_>=self.used.iter().filter(|v|v[1]==dword&&(v[4]>>8)&255==4).collect();
        if used.len()!=1||used[0][2]!=register{return false;}
        let (class,location,psv_type)=match kind{
            0=>(0x300,0x408,3),1=>(0x303,0x408,6),2=>(0x302,0x404,2),_=>return false,
        };
        if (used[0][0],used[0][4])!=(class,location){return false;}
        let psv:Vec<_>=self.psv.iter().filter(|r|r[0]==psv_type&&r[2]<=register&&register<=r[3]).collect();
        if psv.len()!=1||*psv[0]!=[psv_type,space,register,register]{return false;}
        // An identical register/class at another slot is ambiguous, including
        // a different physical table. The translated descriptor has one value.
        if self.used.iter().filter(|v|v[0]==class&&v[2]==register).count()!=1{return false;}
        true
    }
}
/// Physical graphics metadata is stage-specific and does not by itself
/// describe the guest logical table or the compiler's packed pointer ABI.
#[derive(Clone,Copy,Debug,Eq,PartialEq,Ord,PartialOrd)]
pub(crate) struct GraphicsPhysicalResource{
    pub class:u32,pub space:u32,pub register:u32,pub byte_offset:u32,
}
#[derive(Debug,Eq,PartialEq)]
pub(crate) struct GraphicsPhysicalBindings{
    pub resources:Vec<GraphicsPhysicalResource>,
    pub inline:Option<(usize,u32)>,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsLogicalSlot{
    pub byte_offset:u32,pub parameter:usize,pub descriptor:u32,pub flags:u32,
}
/// A physical requirement is distinct from its logical source. An absent
/// declaration is retained as evidence, never assigned a guessed root slot.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub(crate) struct GraphicsSourceRequirement{
    pub stage:u32,
    pub resource:GraphicsPhysicalResource,
    pub location:Option<crate::rootsig::BindingLocation>,
}
impl GraphicsSourceRequirement{
    fn table_slot(self)->Result<GraphicsLogicalSlot,String>{
        use crate::rootsig::BindingLocation;
        let r=self.resource;
        match self.location{
            Some(BindingLocation::Table{parameter,descriptor,flags}) if flags&!1==0=>
                Ok(GraphicsLogicalSlot{byte_offset:r.byte_offset,parameter,descriptor,flags}),
            Some(BindingLocation::Table{flags,..})=>
                Err(format!("unsupported graphics table flags: stage={} class={} space={} reg={} flags={flags:#x}",self.stage,r.class,r.space,r.register)),
            Some(other)=>
                Err(format!("non-table graphics source: stage={} class={} space={} reg={} location={other:?}",self.stage,r.class,r.space,r.register)),
            None=>
                Err(format!("physical graphics register not declared in root: stage={} class={} space={} reg={}",self.stage,r.class,r.space,r.register)),
        }
    }
}
/// Project the complete classified requirements onto the currently executable
/// root-table ABI. All missing/non-table sources are reported together; none
/// can disappear behind an earlier failure. Cross-stage aliases are rejected.
fn graphics_table_slots(requirements:&[GraphicsSourceRequirement])->Result<Vec<GraphicsLogicalSlot>,String>{
    let mut by_offset=std::collections::BTreeMap::new();
    let mut by_logical=std::collections::BTreeMap::new();
    let mut failures=Vec::new();
    for req in requirements{
        match req.table_slot(){
            Ok(slot)=>{
                if let Some(old)=by_offset.insert(slot.byte_offset,slot){
                    if old!=slot{return Err("conflicting graphics stage logical slot".into());}
                }
                if let Some(old)=by_logical.insert((slot.parameter,slot.descriptor),slot.byte_offset){
                    if old!=slot.byte_offset{return Err("aliased graphics logical slot".into());}
                }
            },
            Err(why)=>failures.push(why),
        }
    }
    if !failures.is_empty(){return Err(failures.join("; "));}
    Ok(by_offset.into_values().collect())
}
impl GraphicsPhysicalBindings{
    /// Classify physical resource records against the decoded root, preserving
    /// absent and non-table declarations instead of conflating them.
    pub(crate) fn source_requirements(&self,sig:&crate::rootsig::Signature,stage:u32)
        ->Result<Vec<GraphicsSourceRequirement>,String>{
        use crate::rootsig::RegisterClass;
        crate::rootsig::retained_root_cost(sig)?;
        if !matches!(stage,1|5)||!sig.stage_allowed(stage){
            return Err("invalid graphics table stage".into());
        }
        let mut result=Vec::with_capacity(self.resources.len());
        let mut physical=std::collections::BTreeSet::new();
        for r in &self.resources{
            let class=match r.class{0=>RegisterClass::Srv,2=>RegisterClass::Cbv,_=>return Err("unknown graphics resource class".into())};
            if r.byte_offset%32!=0||r.byte_offset>=1024||!physical.insert(r.byte_offset){
                return Err("invalid physical graphics slot".into());
            }
            let location=sig.resolve_register(class,r.space,r.register,stage)?;
            result.push(GraphicsSourceRequirement{stage,resource:*r,location});
        }
        result.sort_unstable_by_key(|r|r.resource.byte_offset);
        Ok(result)
    }
    /// Preserve the original table-only execution contract. Volatile
    /// descriptors still require an execution-time snapshot.
    pub(crate) fn logical_slots(&self,sig:&crate::rootsig::Signature,stage:u32)
        ->Result<Vec<GraphicsLogicalSlot>,String>{
        graphics_table_slots(&self.source_requirements(sig,stage)?)
    }
    pub(crate) fn parse(shader:&[u8],signature:&crate::rootsig::Signature,stage:u32)->Result<Self,String>{
        let (kind,slot)=match stage{1=>(1,4),5=>(0,5),_=>return Err("unsupported physical graphics stage".into())};
        let m=PhysicalComputeBindings::parse_stage(shader,kind,slot)?;
        Self::from_rows(&m,signature,stage)
    }
    fn from_rows(m:&PhysicalComputeBindings,sig:&crate::rootsig::Signature,stage:u32)->Result<Self,String>{
        use crate::rootsig::{BindingLocation,RegisterClass};
        if !matches!(stage,1|5)||!sig.stage_allowed(stage){return Err("graphics stage denied".into());}
        let mut resources=Vec::new();let mut inline=None;
        let mut seen=std::collections::BTreeSet::new();
        let mut offsets=std::collections::BTreeSet::new();
        for row in &m.used{
            let [class,offset,register,aux,location]=*row;
            if class==2{
                if offset!=0||aux!=0||location!=0x10904||inline.is_some()||
                    m.users.iter().filter(|v|v[0]==0&&v[3]==register).copied().collect::<Vec<_>>()!=
                    [[0,0,2,register,0x109]]||
                    m.psv.iter().filter(|v|v[0]==2&&v[2]<=register&&register<=v[3]).copied().collect::<Vec<_>>()!=
                    [[2,0,register,register]]{
                    return Err("unresolved graphics inline constant evidence".into());
                }
                let Some(BindingLocation::Constants{parameter,words:2})=sig.resolve_register(RegisterClass::Cbv,0,register,stage)?
                    else{return Err("graphics inline root mismatch".into());};
                // The high byte of the original inline location names
                // parameter 1; matching a register in another parameter
                // does not establish this physical layout.
                if parameter!=1{return Err("graphics inline parameter ordinal mismatch".into());}
                inline=Some((parameter,2));
                if !seen.insert([2,0,register,register]){return Err("duplicate graphics inline PSV".into());}
                continue;
            }
            let (kind,ty)=match (class,aux,location){
                (0x300,4,0x808)=>(0,3),
                (0x302,0,0x804)=>(2,2),
                _=>return Err("unsupported graphics physical resource class".into()),
            };
            if offset%8!=0||offset>=256||!offsets.insert(offset)||
                m.users.iter().filter(|v|v[0]==3&&v[1]==offset&&v[4]==8).copied().collect::<Vec<_>>()!=
                [[3,offset,1,register,8]]{
                return Err("unresolved graphics table word offset".into());
            }
            let psv:Vec<_>=m.psv.iter().filter(|v|v[0]==ty&&v[2]<=register&&register<=v[3]).collect();
            if psv.len()!=1||*psv[0]!=[ty,1,register,register]||!seen.insert(*psv[0]){
                return Err("unresolved graphics physical PSV resource".into());
            }
            resources.push(GraphicsPhysicalResource{class:kind,space:1,register,byte_offset:offset*4});
        }
        if seen.len()!=m.psv.len(){return Err("incomplete graphics physical resource evidence".into());}
        resources.sort_unstable_by_key(|r|r.byte_offset);
        Ok(Self{resources,inline})
    }
}
/// A shared physical table is only established when both original stages
/// carry identical complete user-data records. Retain the independently
/// corroborated consumed slots; unused user rows are not resource bindings.
pub(crate) struct GraphicsPairBindings{
    vertex:GraphicsPhysicalBindings,fragment:GraphicsPhysicalBindings,
    sampler_word:Option<u32>,
}
impl GraphicsPairBindings{
    pub(crate) fn parse(vs:&[u8],ps:&[u8],sig:&crate::rootsig::Signature)->Result<Self,String>{
        let v=PhysicalComputeBindings::parse_stage(vs,1,4)?;
        let p=PhysicalComputeBindings::parse_stage(ps,0,5)?;
        Self::from_rows(&v,&p,sig)
    }
    fn from_rows(v:&PhysicalComputeBindings,p:&PhysicalComputeBindings,sig:&crate::rootsig::Signature)->Result<Self,String>{
        if v.users!=p.users{return Err("graphics stage user-data layouts differ".into());}
        // Class 6 is the direct sampler-heap base record, not a table
        // descriptor. Only the exact observed singleton encoding is
        // recognized. This does not prove a dynamic index is in bounds.
        let sampler_rows:Vec<_>=v.users.iter().filter(|r|r[0]==6).copied().collect();
        let sampler_word=if sampler_rows==[[6,0,1,0,11]]{Some(11)}else{None};
        let pair=Self{vertex:GraphicsPhysicalBindings::from_rows(v,sig,1)?,
            fragment:GraphicsPhysicalBindings::from_rows(p,sig,5)?,sampler_word};
        pair.shared_resources()?;
        Ok(pair)
    }
    pub(crate) fn shared_resources(&self)->Result<GraphicsPhysicalBindings,String>{
        let mut resources=std::collections::BTreeMap::new();
        for r in self.vertex.resources.iter().chain(&self.fragment.resources){
            if let Some(old)=resources.insert(r.byte_offset,*r){
                if old!=*r{return Err("conflicting graphics stage physical slot".into());}
            }
        }
        let inline=match (self.vertex.inline,self.fragment.inline){
            (Some(a),Some(b)) if a!=b=>return Err("conflicting graphics stage inline constants".into()),
            (a,b)=>a.or(b),
        };
        Ok(GraphicsPhysicalBindings{resources:resources.into_values().collect(),inline})
    }
    /// Separate physical capture coordinate space. FSSM table offsets
    /// describe the bytes addressed from the original s8 table pointer;
    /// they need not equal the serialized logical root offsets. Only the
    /// bounded single-table, volatile profile can be observed here.
    /// This does NOT extend the declared root or authorize shader execution.
    pub(crate) fn raw_capture_slots(&self,sig:&crate::rootsig::Signature)
        ->Result<Vec<GraphicsLogicalSlot>,String>{
        use crate::rootsig::Binding;
        crate::rootsig::retained_root_cost(sig)?;
        // Ordinary roots do not carry the direct sampler heap flag.
        // They may use split shader arguments, but their descriptor sources
        // must be independently resolved by register and stage. Repack
        // those exact descriptors into the shader's physical table offsets.
        if sig.flags&0x800==0{
            if !matches!(sig.version,1|2)||!sig.static_samplers.is_empty()||sig.parameters.is_empty()||
                !sig.stage_allowed(1)||!sig.stage_allowed(5)||
                sig.parameters[1..].iter().any(|p|!matches!(&p.binding,Binding::Constants{..})){
                return Err("unsupported logical split root profile".into());
            }
            match self.logical_slots(sig){
                Ok(slots)=>{
                    if slots.is_empty()||slots.len()>32||slots.iter().any(|s|s.parameter!=0||s.byte_offset>=1024||s.byte_offset%32!=0){
                        return Err("unsupported logical split table extent".into());
                    }
                    return Ok(slots);
                },
                Err(logical_error)=>{
                    // A finite logical declaration need not enumerate the
                    // physical entries addressed from the same table base.
                    // Keep this recovery strictly in raw coordinates. Do
                    // not mix logical offsets and physical offsets, or
                    // infer a different table, class, space or visibility.
                    let root=&sig.parameters[0];
                    let Binding::Table(ranges)=&root.binding else{return Err(logical_error);};
                    let [range]=ranges.as_slice() else{return Err(logical_error);};
                    if sig.version!=2||root.visibility!=0||range.flags!=1||
                        !matches!(range.kind,0|2)||!matches!(range.offset,0|u32::MAX)||
                        range.count==0||range.count==u32::MAX||self.sampler_word.is_some(){
                        return Err(logical_error);
                    }
                    crate::rootsig::table_spans(ranges)?;
                    let req=self.source_requirements(sig)?;
                    let shared=self.shared_resources()?;
                    if req.is_empty()||req.iter().any(|r|r.location.is_some())||
                        shared.resources.is_empty()||shared.resources.len()>32||
                        shared.resources.iter().any(|r|r.class!=range.kind||r.space!=range.space||
                            r.byte_offset%32!=0||r.byte_offset>=1024)||
                        !shared.resources.iter().any(|r|r.byte_offset/32<range.count)||
                        !shared.resources.iter().any(|r|r.byte_offset/32>=range.count){
                        return Err(logical_error);
                    }
                    // Pair parsing has independently checked both stages'
                    // user-data, used-resource and PSV records. The guest
                    // collector must still validate each actual heap slot
                    // and the host must resolve its live resource backing.
                    return Ok(shared.resources.iter().map(|r|GraphicsLogicalSlot{
                        byte_offset:r.byte_offset,parameter:0,descriptor:r.byte_offset/32,flags:1
                    }).collect());
                }
            }
        }
        if sig.version!=2||!sig.stage_allowed(1)||!sig.stage_allowed(5)||
            !sig.static_samplers.is_empty()||sig.parameters.is_empty(){
            return Err("unsupported physical graphics root profile".into());
        }
        let root=&sig.parameters[0];
        let Binding::Table(ranges)=&root.binding else{return Err("physical graphics table ordinal".into());};
        if root.visibility!=0||ranges.is_empty()||ranges.iter().any(|r|!matches!(r.kind,0|2)||r.flags!=1)||
            sig.parameters[1..].iter().any(|p|!matches!(&p.binding,Binding::Constants{..})){
            return Err("ambiguous physical graphics table base".into());
        }
        crate::rootsig::table_spans(ranges)?;
        let shared=self.shared_resources()?;
        if shared.resources.is_empty()||shared.resources.len()>32{return Err("physical graphics capture budget".into());}
        let mut result=Vec::with_capacity(shared.resources.len());
        for r in shared.resources{
            if r.byte_offset%32!=0||r.byte_offset>=1024||!matches!(r.class,0|2){
                return Err("physical graphics record extent".into());
            }
            // descriptor is the RAW slot index from the bound table base.
            // Never use this as a logical descriptor coordinate.
            result.push(GraphicsLogicalSlot{byte_offset:r.byte_offset,parameter:0,descriptor:r.byte_offset/32,flags:1});
        }
        Ok(result)
    }
    pub(crate) fn raw_table_stages(&self)->u32{
        (if self.vertex.resources.is_empty(){0}else{2})|(if self.fragment.resources.is_empty(){0}else{32})
    }
    pub(crate) fn sampler_word(&self)->Option<u32>{self.sampler_word}
    pub(crate) fn stage_inline(&self,stage:u32)->Option<(usize,u32)>{
        match stage{1=>self.vertex.inline,5=>self.fragment.inline,_=>None}
    }
    /// Keep all stage-specific requirements, including unresolved registers.
    pub(crate) fn source_requirements(&self,sig:&crate::rootsig::Signature)->Result<Vec<GraphicsSourceRequirement>,String>{
        self.shared_resources()?;
        let mut result=self.vertex.source_requirements(sig,1)?;
        result.extend(self.fragment.source_requirements(sig,5)?);
        Ok(result)
    }
    /// Both stages must independently resolve visibility and register
    /// identity; matching physical records alone do not prove root mapping.
    pub(crate) fn logical_slots(&self,sig:&crate::rootsig::Signature)->Result<Vec<GraphicsLogicalSlot>,String>{
        graphics_table_slots(&self.source_requirements(sig)?)
    }
}
pub(crate) fn validate_if_container(data:&[u8])->Result<(),String>{
    if data.starts_with(b"DXBC"){validate_dxbc(data)}else{Ok(())}
}
#[cfg(test)]
mod tests{
    use super::*;
    fn bytes(words:&[u32])->Vec<u8>{words.iter().flat_map(|x|x.to_le_bytes()).collect()}
    #[test]fn graphics_psv_zero_count_has_no_stride(){
        let mut psv=vec![0u8;56];
        psv[..4].copy_from_slice(&48u32.to_le_bytes());
        psv[28]=1;
        assert!(psv_resources(&psv,1).unwrap().is_empty());
        psv[28]=0;
        assert!(psv_resources(&psv,0).unwrap().is_empty());
        assert!(psv_resources(&psv[..55],0).is_err());
        psv[28]=5;
        assert!(psv_resources(&psv,5).is_err());
        psv[28]=1;
        psv[52..56].copy_from_slice(&129u32.to_le_bytes());
        assert!(psv_resources(&psv,1).unwrap_err().contains("count=129"));
        psv[52..56].copy_from_slice(&1u32.to_le_bytes());
        assert!(psv_resources(&psv,1).is_err());
        psv.extend(16u32.to_le_bytes());
        psv.extend(bytes(&[3,1,7,7]));
        assert_eq!(psv_resources(&psv,1).unwrap(),[[3,1,7,7]]);
    }
    #[test]fn graphics_resource_free_stage_preserves_pair_requirements(){
        use crate::rootsig::{Binding,Parameter,Range,Signature};
        let sig=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![Range{kind:0,count:1,register:2,space:1,flags:1,offset:0}])}]};
        let users=vec![[3,0,1,2,8]];
        let v=PhysicalComputeBindings{users:users.clone(),used:vec![],psv:vec![]};
        let p=PhysicalComputeBindings{users,used:vec![[0x300,0,2,4,0x808]],psv:vec![[3,1,2,2]]};
        let pair=GraphicsPairBindings::from_rows(&v,&p,&sig).unwrap();
        assert_eq!(pair.raw_table_stages(),32);
        assert_eq!(pair.logical_slots(&sig).unwrap().len(),1);
        assert_eq!(pair.raw_capture_slots(&sig).unwrap().len(),1);
        let mut ordinary=sig.clone();ordinary.flags=1;
        let Binding::Table(ranges)=&mut ordinary.parameters[0].binding else{unreachable!()};
        ranges[0].offset=7;
        assert_eq!(pair.raw_capture_slots(&ordinary).unwrap(),[
            GraphicsLogicalSlot{byte_offset:0,parameter:0,descriptor:7,flags:1}]);
        let plan=crate::rootsig::GraphicsArgumentPlan::from_raw_pair_metadata(&ordinary,&pair,0,1<<8).unwrap();
        assert!(plan.raw_physical());
        let Binding::Table(ranges)=&mut ordinary.parameters[0].binding else{unreachable!()};
        ranges[0].register=3;
        assert!(pair.raw_capture_slots(&ordinary).is_err());
        let mut bad=PhysicalComputeBindings{users:v.users.clone(),used:vec![],psv:p.psv.clone()};
        assert!(GraphicsPairBindings::from_rows(&bad,&p,&sig).is_err());
        bad.psv.clear();bad.users.clear();
        // An absent user-data layout is not evidence that the two stages
        // share the same physical layout.
        assert!(GraphicsPairBindings::from_rows(&bad,&p,&sig).is_err());
    }
    #[test]fn inline_constant_is_not_table_slot_zero(){
        use crate::rootsig::{Binding,Parameter,Range,Signature};
        let register=37;let space=0;
        let mut sig=Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![Range{kind:1,count:1,register:5,space:1,flags:1,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Constants{register,space,words:1}},
        ]};
        let mut m=PhysicalComputeBindings{
            users:vec![[3,0,1,5,4],[0,0,1,register,0x105]],
            used:vec![[0x303,0,5,4,0x408],[2,0,register,0,0x10504]],
            psv:vec![[6,1,5,5],[2,space,register,register]],
        };
        assert_eq!(m.inline_constant_parameter(&sig,space,register),Some(1));
        assert!(m.corroborates(1,1,5,0));
        assert!(!m.corroborates(2,space,register,0));
        assert_eq!(m.inline_constant_parameter(&sig,1,register),None);
        m.used.push(m.used[1]);assert_eq!(m.inline_constant_parameter(&sig,space,register),None);m.used.pop();
        m.users[1][4]=5;assert_eq!(m.inline_constant_parameter(&sig,space,register),None);m.users[1][4]=0x105;
        sig.parameters[1].binding=Binding::Constants{register,space,words:2};
        assert_eq!(m.inline_constant_parameter(&sig,space,register),None);
    }
    #[test]fn physical_compute_three_way_contract(){
        let mut m=PhysicalComputeBindings{
            users:vec![[3,0,1,10,4],[3,8,1,11,4],[3,16,1,7,4]],
            used:vec![[0x300,0,10,0,0x408],[0x303,8,11,0,0x408],[0x302,16,7,0,0x404]],
            psv:vec![[3,1,10,10],[6,1,11,11],[2,1,7,7]],
        };
        assert!(m.corroborates(0,1,10,0));assert!(m.corroborates(1,1,11,32));assert!(m.corroborates(2,1,7,64));
        assert!(!m.corroborates(0,1,10,32));assert!(!m.corroborates(0,0,10,0));
        m.psv.push([3,0,10,10]);assert!(!m.corroborates(0,1,10,0));m.psv.pop();
        m.users.push([3,0,1,10,4]);assert!(!m.corroborates(0,1,10,0));m.users.pop();
        m.used.push([0x300,24,10,0,0x408]);assert!(!m.corroborates(0,1,10,0));m.used.pop();
        m.used[0][4]=0x10408;assert!(!m.corroborates(0,1,10,0));
    }
    // Structural wire regression, not shader execution or a title fixture.
    #[test]fn graphics_pair_shared_layout(){
        use crate::rootsig::{Binding,Parameter,Range,Signature};
        let sig=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:0,count:1,register:2,space:1,flags:1,offset:u32::MAX},
                Range{kind:2,count:1,register:0,space:1,flags:1,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Constants{register:500,space:0,words:2}}]};
        let users=vec![[3,0,1,2,8],[3,8,1,0,8],[0,0,2,500,0x109],[6,0,1,0,11]];
        let v=PhysicalComputeBindings{users:users.clone(),used:vec![[0x302,8,0,0,0x804]],psv:vec![[2,1,0,0]]};
        let mut p=PhysicalComputeBindings{users,used:vec![[0x300,0,2,4,0x808],[2,0,500,0,0x10904]],
            psv:vec![[3,1,2,2],[2,0,500,500]]};
        let pair=GraphicsPairBindings::from_rows(&v,&p,&sig).unwrap();
        assert_eq!(pair.shared_resources().unwrap().resources.len(),2);
        assert_eq!(pair.shared_resources().unwrap().inline,Some((1,2)));
        assert_eq!(pair.logical_slots(&sig).unwrap(),[
            GraphicsLogicalSlot{byte_offset:0,parameter:0,descriptor:0,flags:1},
            GraphicsLogicalSlot{byte_offset:32,parameter:0,descriptor:1,flags:1}]);
        use crate::rootsig::{GraphicsArgumentPlan,GraphicsWordMapping,GraphicsWordSource};
        let mappings=[
            GraphicsWordMapping{destination:3,stages:2,source:GraphicsWordSource::TableWord{parameter:0,descriptor:1,word:2}},
            GraphicsWordMapping{destination:3,stages:32,source:GraphicsWordSource::PhysicalTablePointer{parameter:0}},
            GraphicsWordMapping{destination:7,stages:32,source:GraphicsWordSource::Constant{parameter:1,word:1}},
        ];
        let plan=GraphicsArgumentPlan::new(&sig,1<<3,(1<<3)|(1<<7),&mappings).unwrap();
        assert!(plan.validate_pair_sources(&sig,&pair).is_ok());
        let mut bad=mappings;bad[0].source=GraphicsWordSource::TableWord{parameter:0,descriptor:0,word:2};
        assert!(GraphicsArgumentPlan::new(&sig,1<<3,(1<<3)|(1<<7),&bad).unwrap().validate_pair_sources(&sig,&pair).is_err());
        let mut bad=mappings;bad[0].source=GraphicsWordSource::Constant{parameter:1,word:0};
        assert!(GraphicsArgumentPlan::new(&sig,1<<3,(1<<3)|(1<<7),&bad).unwrap().validate_pair_sources(&sig,&pair).is_err());
        let mut bad=mappings;bad[1].source=GraphicsWordSource::DirectSamplerPointer;
        assert!(GraphicsArgumentPlan::new(&sig,1<<3,(1<<3)|(1<<7),&bad).unwrap().validate_pair_sources(&sig,&pair).is_err());
        let vmask=(1u64<<8)|(3u64<<32);
        let pmask=vmask|(1<<9)|(1<<11);
        let inferred=GraphicsArgumentPlan::from_pair_metadata(&sig,&pair,vmask,pmask).unwrap();
        let payload=inferred.snapshot_stages(&sig,|stage,source|Some(match source{
            GraphicsWordSource::PhysicalTablePointer{parameter:0}=>0x1000,
            GraphicsWordSource::Constant{parameter:1,word:0}=>42,
            GraphicsWordSource::DirectSamplerPointer if stage==5=>0x2000,
            GraphicsWordSource::ArenaBaseWord{word}=>0x1234+word,
            _=>panic!("unexpected source"),
        })).unwrap();
        assert_eq!(payload.vertex.push[8],0x1000);assert_eq!(payload.fragment.push[8],0x1000);
        assert_eq!(payload.fragment.push[9],42);assert_eq!(payload.fragment.push[11],0x2000);
        assert_eq!(payload.vertex.tail[..2],[0x1234,0x1235]);
        assert_eq!(payload.fragment.tail[..2],[0x1234,0x1235]);
        assert!(GraphicsArgumentPlan::from_pair_metadata(&sig,&pair,vmask|1,pmask).is_err());
        let mut denied=sig.clone();denied.flags&=!0x800;
        assert!(GraphicsArgumentPlan::from_pair_metadata(&denied,&pair,vmask,pmask).is_err());
        let mut absent_v=v.users.clone();absent_v.retain(|r|r[0]!=6);
        let absent=GraphicsPairBindings::from_rows(
            &PhysicalComputeBindings{users:absent_v.clone(),used:v.used.clone(),psv:v.psv.clone()},
            &PhysicalComputeBindings{users:absent_v,used:p.used.clone(),psv:p.psv.clone()},&sig).unwrap();
        assert!(GraphicsArgumentPlan::from_pair_metadata(&sig,&absent,vmask,pmask).is_err());
        let mut wrong=sig.clone();
        let Binding::Table(r)=&mut wrong.parameters[0].binding else{unreachable!()};
        r[1].register=3;
        assert!(pair.logical_slots(&wrong).is_err());
        // The physical capture path must keep physical offset 32 even
        // when logical register resolution no longer matches the root.
        let raw=pair.raw_capture_slots(&wrong).unwrap();
        assert_eq!(raw[1].descriptor,1);
        assert!(pair.logical_slots(&wrong).is_err());
        assert!(GraphicsArgumentPlan::from_pair_metadata(&wrong,&pair,vmask,pmask).is_err());
        let raw_plan=GraphicsArgumentPlan::from_raw_pair_metadata(&wrong,&pair,vmask,pmask).unwrap();
        assert!(raw_plan.raw_physical());
        assert!(raw_plan.validate_pair_sources(&wrong,&pair).is_err());
        let words=raw_plan.snapshot_stages(&wrong,|_,source|Some(match source{
            GraphicsWordSource::PhysicalTablePointer{parameter:0}=>0x2000,
            GraphicsWordSource::Constant{parameter:1,word:0}=>17,
            GraphicsWordSource::DirectSamplerPointer=>0x3000,
            GraphicsWordSource::ArenaBaseWord{word}=>word+0x100,
            _=>panic!("unexpected raw source"),
        })).unwrap();
        assert_eq!(words.vertex.push[8],0x2000);
        assert_eq!(words.fragment.push[9],17);
        assert_eq!(words.fragment.push[11],0x3000);
        assert!(GraphicsArgumentPlan::from_raw_pair_metadata(&wrong,&pair,vmask|1,pmask).is_err());
        let mut static_root=sig.clone();
        let Binding::Table(r)=&mut static_root.parameters[0].binding else{unreachable!()};
        r[0].flags=0;
        assert!(pair.raw_capture_slots(&static_root).is_err());
        let mut ambiguous=sig.clone();ambiguous.parameters.push(sig.parameters[0].clone());
        assert!(pair.raw_capture_slots(&ambiguous).is_err());
        let wide_users=vec![[3,0,1,7,8],[3,8,1,8,8],[3,24,1,0,8],
            [0,0,2,500,0x109],[6,0,1,0,11]];
        let wide_v=PhysicalComputeBindings{users:wide_users.clone(),
            used:vec![[0x302,24,0,0,0x804]],psv:vec![[2,1,0,0]]};
        let wide_p=PhysicalComputeBindings{users:wide_users,
            used:vec![[0x300,0,7,4,0x808],[0x300,8,8,4,0x808],[2,0,500,0,0x10904]],
            psv:vec![[3,1,7,7],[3,1,8,8],[2,0,500,500]]};
        let wide=GraphicsPairBindings::from_rows(&wide_v,&wide_p,&sig).unwrap();
        assert!(wide.logical_slots(&sig).is_err());
        assert_eq!(wide.raw_capture_slots(&sig).unwrap().iter().map(|s|s.descriptor).collect::<Vec<_>>(),[0,1,3]);
        p.users[1][3]=3;
        assert!(GraphicsPairBindings::from_rows(&v,&p,&sig).is_err());
        let mut pair=pair;
        pair.fragment.resources[0].byte_offset=32;
        assert!(pair.shared_resources().is_err());
    }
    #[test]fn graphics_complete_source_reconciliation(){
        use crate::rootsig::{Binding,BindingLocation,Parameter,Range,Signature};
        let sig=Signature{version:2,flags:0,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:0,count:2,register:10,space:2,flags:1,offset:4}])},
            Parameter{visibility:1,binding:Binding::Address{kind:2,register:17,space:2,flags:0}},
            Parameter{visibility:5,binding:Binding::Constants{register:21,space:2,words:4}},
        ]};
        let row=|class,register,byte_offset|GraphicsPhysicalResource{class,space:2,register,byte_offset};
        let pair=GraphicsPairBindings{
            vertex:GraphicsPhysicalBindings{resources:vec![row(0,10,0),row(2,17,32),row(2,99,64)],inline:None},
            fragment:GraphicsPhysicalBindings{resources:vec![row(0,10,0),row(0,11,96),row(2,21,128),row(0,98,160)],inline:None},
            sampler_word:None,
        };
        let req=pair.source_requirements(&sig).unwrap();
        assert_eq!(req.len(),7);
        assert_eq!(req.iter().filter(|r|r.location.is_none()).count(),2);
        assert_eq!(req[1].location,Some(BindingLocation::Address{parameter:1,flags:0}));
        assert_eq!(req[5].location,Some(BindingLocation::Constants{parameter:2,words:4}));
        let err=pair.logical_slots(&sig).unwrap_err();
        for needle in ["reg=17","reg=99","reg=21","reg=98"]{assert!(err.contains(needle),"{err}");}
        assert_eq!(err.matches("not declared in root").count(),2);
        assert_eq!(err.matches("non-table graphics source").count(),2);
        // Same numeric register in another class or space is not evidence.
        let mut wrong=sig.clone();
        let Binding::Table(ranges)=&mut wrong.parameters[0].binding else{unreachable!()};
        ranges[0].space=3;
        assert!(pair.source_requirements(&wrong).unwrap()[0].location.is_none());
        let mut allowed=sig.clone();
        allowed.parameters[1].visibility=5;
        assert!(pair.source_requirements(&allowed).unwrap()[1].location.is_none());
    }
    #[test]fn graphics_ordinary_physical_table_extension(){
        use crate::rootsig::{Binding,Parameter,Range,Signature,GraphicsArgumentPlan};
        let sig=Signature{version:2,flags:1,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:2,count:1,register:17,space:1,flags:1,offset:0}])}]};
        let users=vec![[3,0,1,4,8],[3,8,1,9,8]];
        let v=PhysicalComputeBindings{users:users.clone(),used:vec![[0x302,0,4,0,0x804]],psv:vec![[2,1,4,4]]};
        let p=PhysicalComputeBindings{users,used:vec![[0x302,8,9,0,0x804]],psv:vec![[2,1,9,9]]};
        let pair=GraphicsPairBindings::from_rows(&v,&p,&sig).unwrap();
        assert!(pair.logical_slots(&sig).is_err());
        assert_eq!(pair.raw_capture_slots(&sig).unwrap(),[
            GraphicsLogicalSlot{byte_offset:0,parameter:0,descriptor:0,flags:1},
            GraphicsLogicalSlot{byte_offset:32,parameter:0,descriptor:1,flags:1}]);
        let plan=GraphicsArgumentPlan::from_raw_pair_metadata(&sig,&pair,1<<8,1<<8).unwrap();
        assert!(plan.raw_physical());
        assert!(plan.validate_pair_sources(&sig,&pair).is_err());
        for (kind,count,register,space,flags,offset) in [
            (0,1,17,1,1,0),(2,2,17,1,1,0),(2,1,4,1,1,0),
            (2,1,17,0,1,0),(2,1,17,1,0,0),(2,1,17,1,1,7),
            (2,u32::MAX,17,1,1,0)]{
            let mut bad=sig.clone();
            bad.parameters[0].binding=Binding::Table(vec![Range{kind,count,register,space,flags,offset}]);
            assert!(pair.raw_capture_slots(&bad).is_err());
        }
        let mut bad=sig.clone();bad.parameters[0].visibility=1;
        assert!(pair.raw_capture_slots(&bad).is_err());
        let mut bad=sig.clone();bad.parameters.push(sig.parameters[0].clone());
        assert!(pair.raw_capture_slots(&bad).is_err());
        let mut bad=p;bad.used[0][1]=16;
        assert!(GraphicsPairBindings::from_rows(&v,&bad,&sig).is_err());
    }
    #[test]fn graphics_logical_slot_reconciliation(){
        use crate::rootsig::{Binding,Parameter,Range,Signature};
        let sig=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![
                Range{kind:0,count:1,register:2,space:1,flags:1,offset:7},
                Range{kind:2,count:1,register:0,space:1,flags:1,offset:u32::MAX}])}]};
        let mut p=GraphicsPhysicalBindings{resources:vec![
            GraphicsPhysicalResource{class:2,space:1,register:0,byte_offset:64},
            GraphicsPhysicalResource{class:0,space:1,register:2,byte_offset:0}],inline:None};
        let expected=[GraphicsLogicalSlot{byte_offset:0,parameter:0,descriptor:7,flags:1},
            GraphicsLogicalSlot{byte_offset:64,parameter:0,descriptor:8,flags:1}];
        assert_eq!(p.logical_slots(&sig,1).unwrap(),expected);
        assert_eq!(p.logical_slots(&sig,5).unwrap(),expected);
        p.resources[0].register=4;assert!(p.logical_slots(&sig,1).is_err());
        p.resources[0].register=0;p.resources[0].space=0;assert!(p.logical_slots(&sig,1).is_err());
        p.resources[0].space=1;p.resources[0].byte_offset=0;assert!(p.logical_slots(&sig,1).is_err());
        p.resources[0].byte_offset=64;
        let mut denied=sig.clone();denied.flags|=2;assert!(p.logical_slots(&denied,1).is_err());
        denied.flags=sig.flags;denied.parameters[0].visibility=5;assert!(p.logical_slots(&denied,1).is_err());
        let mut overlap=sig.clone();overlap.parameters.push(overlap.parameters[0].clone());
        assert!(p.logical_slots(&overlap,5).is_err());
    }
    #[test]fn graphics_physical_metadata_contract(){
        use crate::rootsig::{Binding,Parameter,Range,Signature};
        let sig=Signature{version:2,flags:0x801,static_samplers:vec![],parameters:vec![
            Parameter{visibility:0,binding:Binding::Table(vec![Range{kind:0,count:1,register:2,space:1,flags:1,offset:u32::MAX},
                Range{kind:2,count:1,register:0,space:1,flags:1,offset:u32::MAX}])},
            Parameter{visibility:0,binding:Binding::Constants{register:500,space:0,words:2}}]};
        let mut m=PhysicalComputeBindings{users:vec![[3,0,1,2,8],[3,8,1,5,8],[3,16,1,4,8],
            [0,0,2,500,0x109],[6,0,1,0,11]],used:vec![[0x300,0,2,4,0x808],[0x300,8,5,4,0x808],
            [2,0,500,0,0x10904]],psv:vec![[2,0,500,500],[3,1,2,2],[3,1,5,5]]};
        let a=GraphicsPhysicalBindings::from_rows(&m,&sig,5).unwrap();
        assert_eq!(a.inline,Some((1,2)));assert_eq!(a.resources[1].byte_offset,32);
        m.used[1][1]=0;assert!(GraphicsPhysicalBindings::from_rows(&m,&sig,5).is_err());
        m.used=vec![[0x302,16,4,0,0x804]];m.psv=vec![[2,1,4,4]];
        let a=GraphicsPhysicalBindings::from_rows(&m,&sig,1).unwrap();
        assert_eq!(a.inline,None);assert_eq!(a.resources[0].byte_offset,64);
        m.psv[0][2]=3;assert!(GraphicsPhysicalBindings::from_rows(&m,&sig,1).is_err());
    }
    #[test]fn physical_compute_container_roundtrip(){
        fn put(b:&mut [u8],at:usize,n:u32){b[at..at+4].copy_from_slice(&n.to_le_bytes());}
        fn wide(b:&mut [u8],at:usize,n:u64){b[at..at+8].copy_from_slice(&n.to_le_bytes());}
        fn container(program:&[u8],extra:bool)->Vec<u8>{
            let mut compressed=miniz_oxide::deflate::compress_to_vec_zlib(program,6);
            if extra{compressed.push(0);}
            let mut dxil=vec![0u8;48];put(&mut dxil,0,0x50060);
            dxil[8..12].copy_from_slice(b"DXIL");dxil[24..28].copy_from_slice(b"XDAT");
            put(&mut dxil,28,1);put(&mut dxil,32,36);put(&mut dxil,36,13);
            put(&mut dxil,40,48);put(&mut dxil,44,(24+compressed.len()) as u32);
            dxil.extend(b"XBCH");dxil.extend(3u32.to_le_bytes());dxil.extend((compressed.len() as u64).to_le_bytes());
            dxil.extend((program.len() as u64).to_le_bytes());dxil.extend(compressed);
            while dxil.len()%4!=0{dxil.push(0);}
            let dxil_words=(dxil.len()/4) as u32;put(&mut dxil,4,dxil_words);
            let mut psv=vec![0u8;52];put(&mut psv,0,48);psv[28]=5;
            put(&mut psv,40,8);put(&mut psv,44,8);put(&mut psv,48,1);
            psv.extend(bytes(&[1,16,3,1,10,10]));
            let mut out=vec![0u8;40];out[..4].copy_from_slice(b"DXBC");
            put(&mut out,20,1);put(&mut out,28,2);put(&mut out,32,40);
            out.extend(b"DXIL");out.extend((dxil.len() as u32).to_le_bytes());out.extend(dxil);
            let at=out.len() as u32;put(&mut out,36,at);
            out.extend(b"PSV0");out.extend((psv.len() as u32).to_le_bytes());out.extend(psv);
            let len=out.len() as u32;put(&mut out,24,len);out
        }
        let mut f=vec![0u8;340];
        f[..8].copy_from_slice(b"FSSM\x01\x01\0\0");wide(&mut f,8,324);wide(&mut f,16,6);
        for i in 0..11{wide(&mut f,24+8*i,0xdead_beef_dead_beef);}
        wide(&mut f,112,104);wide(&mut f,120,252);wide(&mut f,128,4);
        wide(&mut f,0xe8,272);wide(&mut f,0xf0,292);put(&mut f,0xf8,1);put(&mut f,0xfc,1);
        put(&mut f,268,0xbf810000);
        f[288..308].copy_from_slice(&bytes(&[3,0,1,10,4]));
        f[308..328].copy_from_slice(&bytes(&[0x300,0,10,0,0x408]));
        let d=container(&f,false);
        assert!(PhysicalComputeBindings::parse(&d).unwrap().corroborates(0,1,10,0));
        assert!(PhysicalComputeBindings::parse(&container(&f,true)).is_err());
        for len in [0,32,d.len()-1]{assert!(PhysicalComputeBindings::parse(&d[..len]).is_err());}
        let mut bad=f.clone();wide(&mut bad,0xe8,252);assert!(PhysicalComputeBindings::parse(&container(&bad,false)).is_err());
        put(&mut f,300,11);
        assert!(!PhysicalComputeBindings::parse(&container(&f,false)).unwrap().corroborates(0,1,10,0));
    }
    #[test]fn checked_dxbc(){
        let d=bytes(&[0x43425844,0,0,0,0,1,52,2,40,44,0x41414141,4,0]);
        assert!(validate_dxbc(&d).is_err()); // second part overlaps first
        let d=bytes(&[0x43425844,0,0,0,0,1,48,1,36,0x41414141,4,7]);
        assert!(validate_dxbc(&d).is_ok());
        for i in 0..d.len(){assert!(validate_dxbc(&d[..i]).is_err());}
        let mut bad=d.clone();bad[32]=0;assert!(validate_dxbc(&bad).is_err());
    }
    #[test]fn compute_metadata(){
        let code=bytes(&[0xbf810000]);
        let fspx=bytes(&[0x58505346,1,1,36,6,32,4,0,0xbf810000]);
        let mut psv=vec![0u8;52];psv[..4].copy_from_slice(&48u32.to_le_bytes());
        psv[20..24].copy_from_slice(&64u32.to_le_bytes());psv[24..28].copy_from_slice(&64u32.to_le_bytes());
        psv[28]=5;psv[40..44].copy_from_slice(&64u32.to_le_bytes());psv[44]=1;psv[48]=1;
        let size=40+8+fspx.len()+8+psv.len();
        let mut d=bytes(&[0x43425844,0,0,0,0,1,size as u32,2,40,(48+fspx.len()) as u32]);
        d.extend(b"FSPX");d.extend((fspx.len() as u32).to_le_bytes());d.extend(&fspx);
        d.extend(b"PSV0");d.extend((psv.len() as u32).to_le_bytes());let at=d.len();d.extend(&psv);
        let m=compute_container(&d).unwrap();
        assert_eq!(m.native.code,code.as_slice());assert_eq!(m.threads,[64,1,1]);assert_eq!(m.waves,Some((64,64)));
        for i in 0..d.len(){assert!(compute_container(&d[..i]).is_err());}
        d[at+28]=0;assert!(compute_container(&d).is_err());d[at+28]=5;
        d[at+40..at+44].copy_from_slice(&u32::MAX.to_le_bytes());assert!(compute_container(&d).is_err());
    }
    #[test]fn accc_configured_container(){
        let state=[0,0,0,0x00010040,1,0x402c0000,4];
        let fspx=bytes(&[0x58505346,1,2,80,0,48,28,0,6,76,4,0,0,0,0,0x00010040,1,0x402c0000,4,0xbf810000]);
        let mut psv=vec![0u8;52];psv[..4].copy_from_slice(&48u32.to_le_bytes());psv[28]=5;psv[40]=64;psv[44]=1;psv[48]=1;
        let size=40+8+fspx.len()+8+psv.len();
        let mut d=bytes(&[0x43425844,0,0,0,0,1,size as u32,2,40,(48+fspx.len()) as u32]);
        d.extend(b"ACCC");d.extend((fspx.len() as u32).to_le_bytes());d.extend(&fspx);
        d.extend(b"PSV0");d.extend((psv.len() as u32).to_le_bytes());let at=d.len();d.extend(&psv);
        let bare=compute_container(&fspx).unwrap();assert_eq!(bare.threads,[64,1,1]);assert_eq!(bare.waves,Some((64,64)));
        let c=compute_container(&d).unwrap();
        assert_eq!(c.native.config,Some(state));assert_eq!(c.waves,None);
        assert_eq!(ComputeState::from_config(state).unwrap(),ComputeState{threads:[64,1,1],wave:64,rsrc1:0x402c0000,rsrc2:4});
        // Unconstrained PSV0 can use state wave, but contradictory declared
        // wave or dimensions cannot be silently ignored.
        d[at+20..at+24].copy_from_slice(&32u32.to_le_bytes());d[at+24..at+28].copy_from_slice(&32u32.to_le_bytes());
        assert!(compute_container(&d).is_err());
        d[at+20..at+28].fill(0);d[at+40]=32;assert!(compute_container(&d).is_err());
        d[at+40]=64;assert!(compute_container(&d).is_ok());
    }
    #[test]fn checked_fspx(){
        let d=bytes(&[0x58505346,1,1,36,6,32,4,0,0xbf810000]);
        assert!(validate_fspx(&d).is_ok());
        let mut bad=d.clone();bad[20]=16;assert!(validate_fspx(&bad).is_err());
        let mut bad=d.clone();bad[24]=3;assert!(validate_fspx(&bad).is_err());
    }
}
