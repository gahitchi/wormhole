// SPDX-License-Identifier: GPL-3.0-only
//! First deliberately narrow RDNA2 scalar decoder and direct SPIR-V emitter.
//! Fixture ABI: one independent scalar input/output per workgroup in set 0 binding 0.
//! SCC and other guest registers are unobservable by this restricted program.
//! This is NOT a general shader ABI, wave implementation, or Xbox shader translator.
use crate::Result;
pub const END: u32 = 0xbf81_0000;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ScalarAdd(u32);
impl ScalarAdd {
    pub fn decode(words: &[u32]) -> Result<Self> {
        if words.len()!=2 || words[1]!=END || words[0]&0xffff_00ff!=0x8000_0000 {
            return Err("unsupported RDNA2 program (only s_add_u32 s0,s0,inline; s_endpgm)".into());
        }
        let src=(words[0]>>8)&255;
        match src {
            128..=192 => Ok(Self(src-128)),
            193..=208 => Ok(Self(0u32.wrapping_sub(src-192))),
            _ => Err("unsupported scalar source".into()),
        }
    }
    pub fn evaluate(self, input:u32)->u32 { input.wrapping_add(self.0) }
    pub fn spirv(self)->Vec<u32> {
        // SPIR-V 1.3, Vulkan storage buffer, 1x1x1 workgroup.
        // IDs: types 1..4, input 5, array/struct/pointer 6..8, SSBO 9,
        // pointer 10, function type 11, constants 12..13, function 14,
        // label 15, gid 16, index 17, element 18, old 19, new 20.
        let mut w=vec![0x0723_0203,0x0001_0300,0,21,0];
        fn op(w:&mut Vec<u32>,code:u32,args:&[u32]) {
            w.push(((args.len() as u32+1)<<16)|code); w.extend_from_slice(args);
        }
        op(&mut w,17,&[1]); // Shader
        op(&mut w,14,&[0,1]); // Logical GLSL450
        op(&mut w,15,&[5,14,0x6e69_616d,0,5]); // GLCompute main
        op(&mut w,16,&[14,17,1,1,1]); // LocalSize
        op(&mut w,71,&[5,11,28]); // BuiltIn GlobalInvocationId
        op(&mut w,71,&[6,6,4]); // ArrayStride
        op(&mut w,71,&[7,2]); // Block
        op(&mut w,72,&[7,0,35,0]); // member Offset
        op(&mut w,71,&[9,34,0]); // DescriptorSet
        op(&mut w,71,&[9,33,0]); // Binding
        op(&mut w,19,&[1]);
        op(&mut w,21,&[2,32,0]);
        op(&mut w,23,&[3,2,3]);
        op(&mut w,32,&[4,1,3]); // Input pointer
        op(&mut w,29,&[6,2]); // runtime array
        op(&mut w,30,&[7,6]);
        op(&mut w,32,&[8,12,7]); // StorageBuffer pointer
        op(&mut w,32,&[10,12,2]);
        op(&mut w,33,&[11,1]);
        op(&mut w,43,&[2,12,0]);
        op(&mut w,43,&[2,13,self.0]);
        op(&mut w,59,&[4,5,1]);
        op(&mut w,59,&[8,9,12]);
        op(&mut w,54,&[1,14,0,11]);
        op(&mut w,248,&[15]);
        op(&mut w,61,&[3,16,5]);
        op(&mut w,81,&[2,17,16,0]);
        op(&mut w,65,&[10,18,9,12,17]);
        op(&mut w,61,&[2,19,18]);
        op(&mut w,128,&[2,20,19,13]); // IAdd
        op(&mut w,62,&[18,20]);
        op(&mut w,253,&[]);
        op(&mut w,56,&[]);
        w
    }
}
pub fn bytes(words:&[u32])->Vec<u8> { words.iter().flat_map(|x|x.to_le_bytes()).collect() }
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn rdna_subset() {
        assert_eq!(ScalarAdd::decode(&[0x80008500,END]).unwrap().evaluate(u32::MAX-1),3);
        assert_eq!(ScalarAdd::decode(&[0x8000c100,END]).unwrap().evaluate(0),u32::MAX);
        for bad in [0x80018500,0x80008501,0x8000ff00,0x90008500] {
            assert!(ScalarAdd::decode(&[bad,END]).is_err());
        }
        assert!(ScalarAdd::decode(&[0x80008500]).is_err());
        assert!(ScalarAdd::decode(&[0x80008500,END,0]).is_err());
    }
}
