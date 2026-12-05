// SPDX-License-Identifier: GPL-3.0-only
//! Canonical depth/stencil aspect transfer contract. The buffer representation
//! is Vulkan aspect-copy data, NOT the original Xbox tiled/metadata layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DepthFamily { D16, D24S8, D32, D32S8 }
impl DepthFamily {
    pub fn from_dxgi(format:u32)->Option<Self>{
        Some(match format{19|20=>Self::D32S8,39|40=>Self::D32,
            44|45=>Self::D24S8,53|55=>Self::D16,_=>return None})
    }
    pub fn attachment_bytes(self)->u64{
        match self{Self::D16=>2,Self::D24S8|Self::D32=>4,Self::D32S8=>8}
    }
    pub fn depth_bytes(self)->u64{if self==Self::D16{2}else{4}}
    pub fn has_stencil(self)->bool{matches!(self,Self::D24S8|Self::D32S8)}
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct Plane { pub offset:u64, pub bytes:u64 }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct TransferLayout { pub depth:Plane, pub stencil:Option<Plane>, pub total:u64 }
fn align4(n:u64)->Option<u64>{Some(n.checked_add(3)?&!3)}
impl TransferLayout {
    /// Each aspect starts at a four-byte aligned buffer offset. Padding is
    /// not pixel data. Single-sample 2D copies, no guest metadata inference.
    pub fn new(family:DepthFamily,width:u32,height:u32)->Option<Self>{
        if width==0||height==0||width>16384||height>16384{return None;}
        let pixels=u64::from(width).checked_mul(u64::from(height))?;
        let depth=Plane{offset:0,bytes:pixels.checked_mul(family.depth_bytes())?};
        let stencil=if family.has_stencil(){Some(Plane{offset:align4(depth.bytes)?,bytes:pixels})}else{None};
        let end=match stencil{Some(p)=>p.offset.checked_add(p.bytes)?,None=>depth.bytes};
        Some(Self{depth,stencil,total:align4(end)?})
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn aspect_layout_family_and_odd_dimensions(){
        for (f,n,d,s) in [(19,8,4,true),(20,8,4,true),(39,4,4,false),(40,4,4,false),
                         (44,4,4,true),(45,4,4,true),(53,2,2,false),(55,2,2,false)]{
            let family=DepthFamily::from_dxgi(f).unwrap();
            assert_eq!(family.attachment_bytes(),n);
            let plan=TransferLayout::new(family,17,9).unwrap();
            assert_eq!(plan.depth.bytes,153*d);
            assert_eq!(plan.stencil.is_some(),s);
            if let Some(p)=plan.stencil{assert_eq!(p.bytes,153);assert_eq!(p.offset%4,0);assert!(p.offset>=plan.depth.bytes);}
            assert_eq!(plan.total%4,0);
        }
        assert!(DepthFamily::from_dxgi(28).is_none());
        assert!(TransferLayout::new(DepthFamily::D32S8,0,9).is_none());
        assert!(TransferLayout::new(DepthFamily::D32S8,16385,1).is_none());
        assert_eq!(TransferLayout::new(DepthFamily::D32S8,2560,1440).unwrap().total,18432000);
    }
}

/// Authority for a complete, single-sample depth/stencil representation.
/// Partial aspect writes must first preserve the other aspect. Operations
/// using this state complete synchronously; it is not a timeline semaphore.
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Authority { Empty, Attachment, Storage, Both, Poisoned }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Representation { Attachment, Storage }
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Transfer { None, ToAttachment, ToStorage }
impl Authority {
    pub fn prepare(self,target:Representation)->Option<Transfer>{
        use Authority::*;
        match (self,target){
            (Empty|Poisoned,_)=>Option::None,
            (Attachment,Representation::Storage)=>Some(Transfer::ToStorage),
            (Storage,Representation::Attachment)=>Some(Transfer::ToAttachment),
            _=>Some(Transfer::None),
        }
    }
    /// Call only after a successful complete transfer or full write.
    pub fn transferred(self,transfer:Transfer)->Option<Self>{
        match (self,transfer){
            (Self::Attachment,Transfer::ToStorage)|(Self::Storage,Transfer::ToAttachment)=>Some(Self::Both),
            (Self::Attachment|Self::Storage|Self::Both,Transfer::None)=>Some(self),
            _=>None,
        }
    }
    pub fn written(self,target:Representation)->Option<Self>{
        if self==Self::Poisoned{return None;}
        Some(match target{Representation::Attachment=>Self::Attachment,Representation::Storage=>Self::Storage})
    }
}
#[cfg(test)]
mod authority_tests {
    use super::*;
    #[test]fn complete_transfer_and_write_transitions(){
        use Authority::*;use Representation as R;
        for bad in [Empty,Poisoned]{
            assert_eq!(bad.prepare(R::Attachment),None);
            assert_eq!(bad.prepare(R::Storage),None);
            assert_eq!(bad.transferred(Transfer::None),None);
        }
        assert_eq!(Poisoned.written(R::Storage),None);
        let a=Empty.written(R::Attachment).unwrap();
        assert_eq!(a.prepare(R::Storage),Some(Transfer::ToStorage));
        assert_eq!(a.transferred(Transfer::ToAttachment),None);
        let both=a.transferred(Transfer::ToStorage).unwrap();
        assert_eq!(both.prepare(R::Storage),Some(Transfer::None));
        assert_eq!(both.prepare(R::Attachment),Some(Transfer::None));
        let b=both.written(R::Storage).unwrap();
        assert_eq!(b.prepare(R::Attachment),Some(Transfer::ToAttachment));
        assert_eq!(b.transferred(Transfer::ToAttachment),Some(Both));
    }
}
