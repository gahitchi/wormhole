// SPDX-License-Identifier: GPL-3.0-only
//! V06E: single authenticated loopback peer, bounded little-endian frames.
//! All GPU work is performed by the native Linux provider, not Wine D3D12.
use std::{io::{self,Read,Write},net::{TcpListener,TcpStream},fs::{File,OpenOptions},
    os::unix::fs::{OpenOptionsExt,FileExt},path::Path,time::{Duration,Instant}};
use wormhole_vulkan::provider as p;
const MAX:usize=16*1024*1024;
const SCRATCH_RETAIN:usize=1024*1024;
const INVALID:i32=-1;
const SIZE:i32=-2;
const BACKEND:i32=-3;
type Reply=std::result::Result<Vec<u8>,i32>;

struct Session{ id:Option<u64> }
impl Drop for Session{fn drop(&mut self){if let Some(id)=self.id.take(){let _=p::wh_native_close_v2(id);}}}
fn u64_at(b:&[u8],i:usize)->u64{u64::from_le_bytes(b[i..i+8].try_into().unwrap())}
fn u32_at(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[i..i+4].try_into().unwrap())}
fn result(code:i32,data:Vec<u8>)->Reply{if code==0{Ok(data)}else{Err(code)}}
// Preserve existing bytes and length on reservation failure. Do not rely on
// infallible Vec growth while handling bounded but potentially large frames.
fn try_resize(buffer:&mut Vec<u8>,n:usize)->std::result::Result<(),i32>{
    if n>buffer.len(){
        buffer.try_reserve_exact(n-buffer.len()).map_err(|_|SIZE)?;
    }
    buffer.resize(n,0);Ok(())
}
fn zeroed(n:usize)->Reply{
    let mut buffer=Vec::new();try_resize(&mut buffer,n)?;Ok(buffer)
}
fn dispatch(s:&mut Session,dir:&[u8],arena:&File,op:u32,b:&[u8],scratch:&mut Vec<u8>)->Reply{
    if op==1{
        if s.id.is_some()||b.len()!=4{return Err(INVALID);}
        let mut id=0;
        let code=unsafe{p::wh_native_open_v2(dir.as_ptr(),dir.len(),u32_at(b,0),&mut id)};
        if code==0{s.id=Some(id);}
        return result(code,vec![]);
    }
    let id=s.id.ok_or(INVALID)?;
    match op{
        // Private, explicitly enabled, normalized native depth/storage
        // protocol. Version 1 does NOT accept raw Xbox resource flags.
        122 if std::env::var("WORMHOLE_NATIVE_DEPTH_STORAGE_CONTROL").as_deref()==Ok("1")=>{
            if b.len()<8||u32_at(b,0)!=1{return Err(INVALID);}
            let command=u32_at(b,4);let b=&b[8..];
            match command{
                1 if b.len()==12=>{
                    let mut out=[0u64;5];
                    let code=p::depth_storage_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),&mut out);
                    result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
                },
                2 if b.len()==12=>{
                    let mut out=0;
                    let code=p::depth_storage_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                3 if b.len()==16=>result(p::depth_storage_clear(id,u64_at(b,0),f32::from_bits(u32_at(b,8)),u32_at(b,12)),vec![]),
                4 if b.len()==8=>result(p::depth_storage_zero(id,u64_at(b,0)),vec![]),
                5 if b.len()==8=>result(p::depth_storage_prepare_attachment(id,u64_at(b,0)),vec![]),
                6 if b.len()==12=>{
                    let n=u32_at(b,8) as usize;
                    if n==0||n>1024*1024{return Err(INVALID);}
                    let mut out=zeroed(n)?;
                    let code=p::depth_storage_read(id,u64_at(b,0),&mut out);
                    result(code,out)
                },
                7 if b.len()==8=>result(p::depth_storage_destroy(id,u64_at(b,0)),vec![]),
                8 if b.len()==20=>{
                    let n=u32_at(b,16) as usize;
                    if n==0||n>1024*1024{return Err(INVALID);}
                    let mut out=zeroed(n)?;
                    let code=p::depth_storage_read_range(id,u64_at(b,0),u64_at(b,8),&mut out);
                    result(code,out)
                },
                _=>Err(INVALID)
            }
        },
        2 if b.is_empty()=>{s.id=None;result(p::wh_native_close_v2(id),vec![])},
        3 if (16..=4+wormhole_vulkan::commands::MAX_INPUT).contains(&b.len())=>{
            let n=u32_at(b,0) as usize;if n==0||n>MAX{return Err(INVALID);}
            let mut out=zeroed(n)?;
            let code=unsafe{p::wh_native_submit_v2(id,b[4..].as_ptr(),b.len()-4,out.as_mut_ptr(),n)};
            result(code,out)
        },
        4 if b.is_empty()=>{let mut t=0;let code=unsafe{p::wh_native_timeline_v2(id,&mut t)};result(code,t.to_le_bytes().to_vec())},
        5 if b.is_empty() => result(p::require_discrete_heaps(id), vec![]),
        10 if b.len()==8=>{let mut buf=0;let code=unsafe{p::wh_native_buffer_create_v2(id,u64_at(b,0),&mut buf)};result(code,buf.to_le_bytes().to_vec())},
        11 if (17..=16+MAX).contains(&b.len())=>result(unsafe{p::wh_native_buffer_write_v2(id,u64_at(b,0),u64_at(b,8),b[16..].as_ptr(),b.len()-16)},vec![]),
        12 if b.len()==20=>{
            let n=u32_at(b,16) as usize;if n==0||n>MAX{return Err(INVALID);}
            let mut out=zeroed(n)?;
            let code=unsafe{p::wh_native_buffer_read_v2(id,u64_at(b,0),u64_at(b,8),out.as_mut_ptr(),n)};
            result(code,out)
        },
        13 if b.len()==28=>result(p::wh_native_buffer_fill_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u32_at(b,24)),vec![]),
        14 if b.len()==40=>result(p::wh_native_buffer_copy_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24),u64_at(b,32)),vec![]),
        15 if b.len()==8=>result(p::wh_native_buffer_destroy_v2(id,u64_at(b,0)),vec![]),
        16 if !b.is_empty()&&b.len()%40==0&&b.len()<=4096*40=>
            result(unsafe{p::wh_native_buffer_copy_many_v2(id,b.as_ptr(),b.len())},vec![]),
        // Extended native texture descriptor: the old array prefix followed by dimension and mip count.
        20|56 if (op==20&&b.len()==36)||(op==56&&b.len()==52)=>{
            let (place,b)=if op==56{(Some((u64_at(b,0),u64_at(b,8))),&b[16..])}else{(None,b)};
            if u32_at(b,28)!=1{return Err(INVALID);}
            let mut image=0;
            let code=p::retail_line_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,24),u32_at(b,32),u32_at(b,8),u32_at(b,12),u64_at(b,16),place,&mut image);
            result(code,image.to_le_bytes().to_vec())
        },
        53 if b.len()==36&&u32_at(b,28)==1=>{
            let mut out=[0u64;2];
            let code=p::retail_line_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,24),u32_at(b,32),u32_at(b,8),u32_at(b,12),u64_at(b,16),&mut out);
            result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        20 if b.len()==8=>{let mut image=0;let code=unsafe{p::wh_native_image_create_v2(id,u32_at(b,0),u32_at(b,4),&mut image)};result(code,image.to_le_bytes().to_vec())},
        20 if b.len()==12=>{let mut image=0;let code=unsafe{p::wh_native_image_create_format_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),&mut image)};result(code,image.to_le_bytes().to_vec())},
        20 if b.len()==16=>{let mut image=0;let code=unsafe{p::wh_native_image_create_usage_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),&mut image)};result(code,image.to_le_bytes().to_vec())},
        20 if b.len()==24=>{let mut image=0;let code=p::retail_small_image_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u64_at(b,16),None,&mut image);result(code,image.to_le_bytes().to_vec())},
        20 if b.len()==28=>{let mut image=0;let code=p::retail_array_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,24),u32_at(b,8),u32_at(b,12),u64_at(b,16),None,&mut image);result(code,image.to_le_bytes().to_vec())},
        21 if !b.is_empty()&&b.len()%48==0&&b.len()<=256*48=>result(unsafe{p::wh_native_image_batch_v2(id,b.as_ptr(),b.len())},vec![]),

        61 if matches!(b.len(),24|32|40)=>{
            let mip=if b.len()==40{(u32_at(b,32),u32_at(b,36))}else{(0,1)};
            let range=if b.len()>=32{Some((u32_at(b,24),u32_at(b,28)))}else{None};
            let mut key=[0u32;8];let code=p::retail_native_view(id,u64_at(b,0),u32_at(b,8),u32_at(b,12),u32_at(b,16),u32_at(b,20),range,mip,&mut key);
            result(code,key.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        61 if b.len()==12=>{
            let mut key=[0u32;8];
            let code=p::retail_image_key(
                id,u64_at(b,0),u32_at(b,8),&mut key
            );
            result(code,key.into_iter()
                .flat_map(u32::to_le_bytes).collect())
        },
        62 if b.len()==36=>{
            let key=std::array::from_fn(
                |i|u32_at(b,i*4)
            );
            let mut image=0u64;
            let code=p::resolve_retail_image(
                id,&key,u32_at(b,32),&mut image
            );
            result(code,image.to_le_bytes().to_vec())
        },

        22 if b.len()==8=>result(p::wh_native_image_destroy_v2(id,u64_at(b,0)),vec![]),
        23 if (15..=3*1024*1024+12).contains(&b.len())=>{let mut pipeline=0;let code=unsafe{p::wh_native_graphics_create_v2(id,b.as_ptr(),b.len(),&mut pipeline)};result(code,pipeline.to_le_bytes().to_vec())},
        39 if (19..=3*1024*1024+16).contains(&b.len())=>{let mut pipeline=0;let code=unsafe{p::wh_native_graphics_create_format_v2(id,b[4..].as_ptr(),b.len()-4,u32_at(b,0),&mut pipeline)};result(code,pipeline.to_le_bytes().to_vec())},
        93 if (59..=3*1024*1024+56).contains(&b.len())=>{
            let mut pipeline=0;
            let state=std::array::from_fn(|i|u32_at(b,i*4));
            let code=p::retail_graphics_state_create(id,&b[44..],state,&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        // Explicit-location input pipeline: eleven state words, layout
        // byte count, exact layout bytes, then the original shader request.
        100 if (75..=3*1024*1024+968).contains(&b.len())=>{
            let size=u32_at(b,44) as usize;
            if !(12..=908).contains(&size)||48+size>=b.len(){return result(-1,vec![]);}
            let state=std::array::from_fn(|i|u32_at(b,i*4));
            let mut pipeline=0;
            let code=p::retail_input_pipeline_create(id,&b[48+size..],state,&b[48..48+size],&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        101 if (104..=1864).contains(&b.len())=>result(p::retail_input_draw(id,b),vec![]),
        // Named D3D input layout. Resolve only using the exact translator's
        // WHPSO2 semantic map; explicit-location opcode 100 remains unchanged.
        102 if (159..=3*1024*1024+3144).contains(&b.len())=>{
            let size=u32_at(b,44) as usize;
            if !(108..=3084).contains(&size)||48+size>=b.len(){return Err(INVALID);}
            let state=std::array::from_fn(|i|u32_at(b,i*4));
            let mut pipeline=0;
            let code=p::retail_named_input_pipeline_create(id,&b[48+size..],state,&b[48..48+size],&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        // Draw-time stride and topology specialization. No shader or
        // root bytes are retransmitted, and the original PSO is unchanged.
        103 if (24..=272).contains(&b.len())=>{
            let mut pipeline=0;
            let code=p::retail_input_specialize(id,u64_at(b,0),&b[8..],&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        // Active depth/stencil PSO: legacy 11 state words, 14 depth words,
        // named-layout byte count, layout bytes (optional), exact shaders.
        104 if (119..=3*1024*1024+3200).contains(&b.len())=>{
            let size=u32_at(b,100) as usize;
            if (size!=0&&!(108..=3084).contains(&size))||104+size>=b.len(){return Err(INVALID);}
            let state=std::array::from_fn(|i|u32_at(b,i*4));
            let depth=std::array::from_fn(|i|u32_at(b,44+i*4));
            let mut pipeline=0;
            let code=p::retail_depth_pipeline_create(id,&b[104+size..],state,depth,&b[104..104+size],&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        105 if b.len()==16=>result(p::retail_depth_clear(id,u64_at(b,0),f32::from_bits(u32_at(b,8)),u32_at(b,12)),vec![]),
        106 if (88..=1880).contains(&b.len())&&u32_at(b,12)==0=>
            result(p::retail_depth_draw(id,u64_at(b,0),u32_at(b,8),&b[16..]),vec![]),
        // MRT PSO: count, primary state, depth state, layout length,
        // per-target states, optional named input layout, exact shader request.
        107 if (159..=3*1024*1024+3456).contains(&b.len())=>{
            let count=u32_at(b,0) as usize;let size=u32_at(b,104) as usize;
            if !(2..=8).contains(&count)||(size!=0&&!(108..=3084).contains(&size)){return Err(INVALID);}
            let start=108+36*(count-1);let end=start+size;
            if end>=b.len(){return Err(INVALID);}
            let state=std::array::from_fn(|i|u32_at(b,4+i*4));
            let depth=std::array::from_fn(|i|u32_at(b,48+i*4));let mut pipeline=0;
            let code=p::retail_mrt_pipeline_create(id,&b[end..],state,depth,&b[108..start],&b[start..end],&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        108 if (96..=1936).contains(&b.len())=>{
            let count=u32_at(b,12) as usize;
            if !(1..=7).contains(&count)||16+8*count+72>b.len(){return Err(INVALID);}
            let end=16+8*count;
            result(p::retail_mrt_draw(id,u64_at(b,0),u32_at(b,8),&b[16..end],&b[end..]),vec![])
        },
        // Unified dynamic draw: depth ID/reference, auxiliary count,
        // viewport/scissor words, auxiliary handles, normalized draw.
        109 if (128..=1976).contains(&b.len())=>{
            let count=u32_at(b,12) as usize;
            if count>7||56+8*count+72>b.len(){return Err(INVALID);}
            let end=56+8*count;
            result(p::retail_dynamic_draw(id,u64_at(b,0),u32_at(b,8),&b[56..end],&b[16..56],&b[end..]),vec![])
        },
        // Descriptor table draw extends the dynamic state packet with
        // a finite set of logical table rows. All counts precede payloads.
        110 if (132..=7100).contains(&b.len())=>{
            let count=u32_at(b,12) as usize;let rows=u32_at(b,56) as usize;
            if count>7||rows>128{return Err(INVALID);}
            let start=60+8*count;let end=start+40*rows;
            if end+72>b.len(){return Err(INVALID);}
            result(p::retail_table_draw(id,u64_at(b,0),u32_at(b,8),&b[60..start],&b[16..56],&b[start..end],&b[end..]),vec![])
        },
        // Indirect graphics: live argument/count buffers followed by the
        // same bounded captured graphics state packet as opcode 110.
        128 if (172..=7140).contains(&b.len())=>{
            let wire=&b[40..];
            let colors=u32_at(wire,12) as usize;let rows=u32_at(wire,56) as usize;
            if colors>7||rows>128{return Err(INVALID);}
            let start=60+8*colors;let end=start+40*rows;
            if end+72>wire.len(){return Err(INVALID);}
            result(p::retail_indirect_draw(id,u64_at(wire,0),u32_at(wire,8),&wire[60..start],&wire[16..56],
                &wire[start..end],&wire[end..],u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24),
                u32_at(b,32),u32_at(b,36)),vec![])
        },
        111 if b.len()==8=>{
            let mut out=[0u32;513];let code=p::retail_graphics_table_plan(id,u64_at(b,0),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        // General raster PSO: nine profile words followed by the MRT
        // request body (one or more color slots).
        112 if (159..=3*1024*1024+3492).contains(&b.len())=>{
            let profile=std::array::from_fn(|i|u32_at(b,i*4));
            let b=&b[36..];let count=u32_at(b,0) as usize;let size=u32_at(b,104) as usize;
            if !(1..=8).contains(&count)||(size!=0&&!(108..=3084).contains(&size)){return Err(INVALID);}
            let start=108+36*(count-1);let end=start+size;
            if end>=b.len(){return Err(INVALID);}
            let state=std::array::from_fn(|i|u32_at(b,4+i*4));
            let depth=std::array::from_fn(|i|u32_at(b,48+i*4));let mut pipeline=0;
            let code=p::retail_profile_pipeline_create(id,&b[end..],state,depth,&b[108..start],&b[start..end],profile,&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        67 if (23..=3*1024*1024+20).contains(&b.len())=>{
            let mut pipeline=0;
            let code=p::retail_graphics_create(id,&b[8..],u32_at(b,0),u32_at(b,4),&mut pipeline);
            result(code,pipeline.to_le_bytes().to_vec())
        },
        // Original 16-byte request describes a flagless 1D image. Extended
        // requests preserve guest dimension, height, flags and alignment.
        75|76 if matches!(b.len(),16|36)=>{
            let extended=b.len()==36;
            let desc=wormhole_vulkan::xg::LinearDesc{
                width:u32_at(b,0),layers:u32_at(b,4),mips:u32_at(b,8),format:u32_at(b,12),
                dimension:if extended{u32_at(b,16)}else{2},height:if extended{u32_at(b,20)}else{1},
                flags:if extended{u32_at(b,24)}else{0},requested:if extended{u64_at(b,28)}else{0},
            };
            if op==75 {
                let mut out=[0;2];let code=p::retail_linear_requirements(id,desc,&mut out);
                result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
            }else{
                let mut out=0;let code=p::retail_linear_create(id,desc,&mut out);
                result(code,out.to_le_bytes().to_vec())
            }
        },
        77|78 if (264..=2*1024*1024+8).contains(&b.len())&&(b.len()-8)%256==0=>
            p::retail_xg_line_transfer(id,u64_at(b,0),&b[8..],op==78),
        95 if b.len()==12=>{
            let mut out=[0u64;2];let code=p::typed_xg_span(id,u64_at(b,0),u32_at(b,8),&mut out);
            result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        96 if b.len()>12&&b.len()<=MAX=>result(p::typed_xg_upload(id,u64_at(b,0),u32_at(b,8),&b[12..]),vec![]),
        97 if b.len()>12&&b.len()<=MAX=>{
            let mut out=zeroed(b.len()-12)?;
            let code=p::typed_xg_read(id,u64_at(b,0),u32_at(b,8),&b[12..],&mut out);result(code,out)
        },
        98|99 if b.len()==36 || (op==99&&b.len()==52)=>{
            let (place,b)=if b.len()==52{(Some((u64_at(b,0),u64_at(b,8))),&b[16..])}else{(None,b)};
            let desc=wormhole_vulkan::xg::TypedLayout{width:u32_at(b,0),height:u32_at(b,4),
                layers:u32_at(b,8),mips:u32_at(b,12),format:u32_at(b,16),layout:u32_at(b,20),
                flags:u32_at(b,24),alignment:u64_at(b,28)};
            if op==99{let mut out=0;let code=p::native_mip_create(id,desc,place,&mut out);return result(code,out.to_le_bytes().to_vec());}
            let mut out=[0u64;2];let code=p::native_mip_requirements(id,desc,&mut out);
            result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        92|94 if b.len()==36=>{
            let desc=wormhole_vulkan::xg::TypedLayout{width:u32_at(b,0),height:u32_at(b,4),
                layers:u32_at(b,8),mips:u32_at(b,12),format:u32_at(b,16),layout:u32_at(b,20),
                flags:u32_at(b,24),alignment:u64_at(b,28)};
            if op==94{let mut out=0;let code=p::typed_xg_create(id,desc,&mut out);return result(code,out.to_le_bytes().to_vec());}
            let mut out=[0u64;2];let code=p::typed_xg_requirements(id,desc,&mut out);
            result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        68 if b.len()==28=>{
            let mut out=[0u64;2];let code=p::retail_xg_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u32_at(b,16),u64_at(b,20),&mut out);
            result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        68 if b.len()==32=>{
            let mut out=[0u64;2];let code=p::retail_volume_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u32_at(b,16),u32_at(b,20),u64_at(b,24),&mut out);
            result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        68 if b.len()==36&&u32_at(b,32)==2=>{let mut out=[0u64;2];let code=p::retail_xg_array_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u32_at(b,16),u32_at(b,20),u64_at(b,24),&mut out);result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        72 if b.len()==20&&u32_at(b,16)==2=>{let mut out=0;let code=p::retail_xg_array_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),&mut out);result(code,out.to_le_bytes().to_vec())},
        72 if b.len()==16=>{let mut out=0;let code=p::retail_volume_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),&mut out);result(code,out.to_le_bytes().to_vec())},
        88 if b.len()==16=>{let mut out=0;let code=p::retail_typed_microtile_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),&mut out);result(code,out.to_le_bytes().to_vec())},
        88 if b.len()==8=>{let mut out=0;let code=p::retail_microtile_create(id,u32_at(b,0),u32_at(b,4),&mut out);result(code,out.to_le_bytes().to_vec())},
        89 if (264..=4*1024*1024+8).contains(&b.len())&&(b.len()-8)%256==0=>
            result(p::retail_microtile_upload(id,u64_at(b,0),&b[8..]),vec![]),
        90 if (264..=4*1024*1024+8).contains(&b.len())&&(b.len()-8)%256==0=>{
            let mut out=zeroed(b.len()-8)?;
            let code=p::retail_microtile_read(id,u64_at(b,0),&b[8..],&mut out);result(code,out)
        },
        69 if (4104..=64*32768+8).contains(&b.len())&&(b.len()-8)%4096==0=>result(p::retail_xg_upload(id,u64_at(b,0),&b[8..]),vec![]),
        70 if b.len()==8||((4104..=64*32768+8).contains(&b.len())&&(b.len()-8)%4096==0)=>{let mut out=zeroed(if b.len()==8{32768}else{b.len()-8})?;let code=p::retail_xg_read(id,u64_at(b,0),&b[8..],&mut out);result(code,out)},
        79 if b.len()==8=>{
            let mut out=[0;2];let code=p::retail_image_masks(id,u64_at(b,0),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        // Private bindless descriptor snapshot lifecycle. The provider
        // validates the envelope, original pair, root and live sources.
        116=>{
            let mut out=0;let code=p::graphics_record_capture(id,b,&mut out);
            result(code,out.to_le_bytes().to_vec())
        },
        117 if b.len()==8=>result(p::graphics_record_release(id,u64_at(b,0)),vec![]),
        118=>{
            let mut out=[0u32;66];let code=p::graphics_record_plan(id,b,&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        119=>{
            let mut out=0;let code=p::graphics_sampler_capture(id,b,&mut out);
            result(code,out.to_le_bytes().to_vec())
        },
        120=>{
            let mut out=[0u32;66];let code=p::graphics_raw_record_plan(id,b,&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        130=>{
            let mut out=[0u32;66];let code=p::graphics_split_route_plan(id,b,&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        121=>{
            let mut out=0;let code=p::graphics_raw_record_capture(id,b,&mut out);
            result(code,out.to_le_bytes().to_vec())
        },
        123=>{
            let mut out=0;let code=p::graphics_raw_live_draw(id,b,&mut out);
            result(code,out.to_le_bytes().to_vec())
        },
        124 if b.is_empty()=>result(p::drain_for_page_mapping(id),vec![]),
        127 if b.len()==48=>result(p::retail_indirect_dispatch(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24),u64_at(b,32),u32_at(b,40),u32_at(b,44)),vec![]),
        126 if b.len()==8=>{
            let mut out=[0u32;3];
            let code=p::retail_feature_format(id,u32_at(b,0),u32_at(b,4),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        125|129 if (op==125&&std::env::var("WORMHOLE_NATIVE_SPARSE_IMAGE_CONTROL").as_deref()==Ok("1"))||
            (op==129&&std::env::var("WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES").as_deref()==Ok("1"))=>{
            if b.len()<8||u32_at(b,0)!=1{return Err(INVALID);}
            let command=u32_at(b,4);let b=&b[8..];
            // Production does not expose private managed bind/transfer controls.
            if op==129&&!matches!(command,1|2|5|6|7|9|10|11|12){return Err(INVALID);}
            match command{
                1 if b.len()==20=>{
                    let mut out=0;
                    let code=p::sparse_image_control_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u32_at(b,16),&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                2 if b.len()==8=>{
                    let mut out=[0u64;13];
                    let code=p::sparse_image_control_geometry(id,u64_at(b,0),&mut out);
                    result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())
                },
                3 if !b.is_empty()&&b.len()%32==0&&b.len()<=4096*32=>{
                    let mut out=0;let code=p::sparse_image_control_bind(id,b,&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                4 if !b.is_empty()&&b.len()%48==0&&b.len()<=4096*48=>{
                    let mut out=0;let code=p::sparse_image_control_transfer(id,b,&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                5 if b.len()==8=>result(p::sparse_image_control_destroy(id,u64_at(b,0)),vec![]),
                6 if b.len()==16=>{
                    let mut out=0;let code=p::sparse_image_control_heap_create(id,u64_at(b,0),u64_at(b,8),&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                7 if b.len()==8=>result(p::sparse_image_control_heap_destroy(id,u64_at(b,0)),vec![]),
                8 if !b.is_empty()&&b.len()%40==0&&b.len()<=4096*40=>{
                    let mut out=0;let code=p::sparse_image_control_explicit_maps(id,b,&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                9 if !b.is_empty()&&b.len()%48==0&&b.len()<=4096*48=>{
                    let mut out=0;let code=p::sparse_image_control_explicit_regions(id,b,&mut out);
                    result(code,out.to_le_bytes().to_vec())
                },
                10 if op==129&&b.len()==36=>result(p::retail_sparse_texture_copy(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),
                    u32_at(b,24),u32_at(b,28),u32_at(b,32)),vec![]),
                11 if op==129&&b.len()==52=>result(p::retail_sparse_texture_region(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),
                    u32_at(b,24),u32_at(b,28),u32_at(b,32),[u32_at(b,36),u32_at(b,40),u32_at(b,44),u32_at(b,48)]),vec![]),
                12 if op==129&&b.len()==48=>result(p::retail_sparse_image_copy(id,u64_at(b,0),u64_at(b,8),u32_at(b,16),u32_at(b,20),
                    [u32_at(b,24),u32_at(b,28),u32_at(b,32),u32_at(b,36)],[u32_at(b,40),u32_at(b,44)]),vec![]),
                _=>Err(INVALID),
            }
        },
        115 if b.len()==8=>{
            let mut out=[0;5];let code=p::retail_dispatch_profile(id,u64_at(b,0),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        87 if b.len()==8=>{
            let mut out=[0;3];let code=p::retail_typed_masks(id,u64_at(b,0),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        114 if (304..=1296).contains(&b.len())&&(b.len()-272)%32==0=>{
            let words=std::array::from_fn(|i|u32_at(b,16+i*4));
            let table:Vec<_>=b[272..].chunks_exact(32).map(|v|std::array::from_fn(|i|u32_at(v,i*4))).collect();
            let mut out=0;let code=p::retail_capture_images_constants(id,u64_at(b,0),&table,u64_at(b,8),&words,&mut out);
            result(code,out.to_le_bytes().to_vec())
        },
        80 if (40..=1032).contains(&b.len())&&(b.len()-8)%32==0=>{
            let table:Vec<_>=b[8..].chunks_exact(32).map(|v|std::array::from_fn(|i|u32_at(v,i*4))).collect();
            let mut out=0;let code=p::retail_capture_images(id,u64_at(b,0),&table,&mut out);result(code,out.to_le_bytes().to_vec())
        },
        81 if b.len()==8=>result(p::retail_release_images(id,u64_at(b,0)),vec![]),
        86 if !b.is_empty()&&b.len()%56==0&&b.len()<=6464*56=>result(p::preflight_timestamp_copies(id,b),vec![]),
        85 if b.is_empty()=>{
            let mut sample=[0u64;3];let code=p::queue_clock_calibration(id,&mut sample);
            result(code,sample.into_iter().flat_map(u64::to_le_bytes).collect())
        },
        82 if b.is_empty()=>{
            let mut hz=0u64;let code=p::queue_timestamp_frequency(id,&mut hz);
            result(code,hz.to_le_bytes().to_vec())
        },
        71 if (10..=2*1024*1024+8).contains(&b.len())=>{let mut out=0;let code=p::retail_compute_create(id,b,&mut out);result(code,out.to_le_bytes().to_vec())},
        24 if b.len()==8=>result(p::wh_native_graphics_destroy_v2(id,u64_at(b,0)),vec![]),
        25 if b.len()==8=>{let mut h=0;let code=unsafe{p::wh_native_heap_create_v2(id,u64_at(b,0),&mut h)};result(code,h.to_le_bytes().to_vec())},
        26 if b.len()==8=>result(p::wh_native_heap_destroy_v2(id,u64_at(b,0)),vec![]),
        27 if b.len()==24=>{let mut v=0;let code=unsafe{p::wh_native_placed_create_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),&mut v)};result(code,v.to_le_bytes().to_vec())},
        28 if b.len()==8=>result(p::wh_native_placed_destroy_v2(id,u64_at(b,0)),vec![]),
        29 if b.len()==8=>{let mut v=0;let code=unsafe{p::wh_native_committed_create_v2(id,u64_at(b,0),&mut v)};result(code,v.to_le_bytes().to_vec())},
        32 if !b.is_empty()&&b.len()%40==0&&b.len()<=4096*40=>{
            let mut ticket=0;let code=unsafe{p::wh_native_buffer_copy_async_v2(id,b.as_ptr(),b.len(),&mut ticket)};
            result(code,ticket.to_le_bytes().to_vec())
        },
        33 if b.len()==8=>result(p::wh_native_wait_ticket_v2(id,u64_at(b,0)),vec![]),
        34 if b.len()==16=>result(p::wh_native_present_v2(id,u64_at(b,0),u64_at(b,8)),vec![]),
        35 if (10..=2*1024*1024+8).contains(&b.len())=>{let mut pso=0;let code=unsafe{p::wh_native_compute_create_v2(id,b.as_ptr(),b.len(),&mut pso)};result(code,pso.to_le_bytes().to_vec())},
        36 if b.len()==24=>result(p::wh_native_compute_dispatch_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16)),vec![]),
        37 if b.len()==8=>result(p::wh_native_compute_destroy_v2(id,u64_at(b,0)),vec![]),
        45 if b.len()==8=>{let mut h=0;let code=unsafe{p::wh_native_sparse_create_v2(id,u64_at(b,0),&mut h)};result(code,h.to_le_bytes().to_vec())},
        46 if b.len()==20=>result(p::wh_native_sparse_set_v2(id,u64_at(b,0),u64_at(b,8),u32_at(b,16)),vec![]),
        47 if b.len()==8=>result(p::wh_native_sparse_destroy_v2(id,u64_at(b,0)),vec![]),
        48 if b.len()==16=>{let mut h=0;let code=unsafe{p::wh_native_tile_pool_create_v2(id,u64_at(b,0),u64_at(b,8),&mut h)};result(code,h.to_le_bytes().to_vec())},
        49 if b.len()==32=>result(p::wh_native_sparse_map_tile_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24)),vec![]),
        50 if b.len()==8=>result(p::wh_native_tile_pool_destroy_v2(id,u64_at(b,0)),vec![]),
        51 if b.len()==40=>result(p::wh_native_sparse_tile_batch_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),u64_at(b,24),u64_at(b,32)),vec![]),
        52 if b.len()>4&&b.len()<=516&&(b.len()-4)%8==0=>result(unsafe{p::wh_native_buffer_residency_v2(id,u32_at(b,0),b[4..].as_ptr(),b.len()-4)},vec![]),
        64 if b.len()==20=>{let mut sizes=[0u64;2];let code=unsafe{p::wh_native_bvh_prebuild_v2(id,u32_at(b,0),u64_at(b,4),u32_at(b,12),u32_at(b,16),sizes.as_mut_ptr())};if code==0{println!("V07 BVH_NATIVE_PREBUILD primitives={} result_bytes={} scratch_bytes={}",u32_at(b,0),sizes[0],sizes[1]);}result(code,sizes.into_iter().flat_map(u64::to_le_bytes).collect())},
        65 if b.len()==12=>{let mut h=0;let code=unsafe{p::wh_native_query_heap_create_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),&mut h)};result(code,h.to_le_bytes().to_vec())},
        66 if b.len()==8=>result(p::wh_native_query_heap_destroy_v2(id,u64_at(b,0)),vec![]),
        73 if b.len()==28=>{let mut out=[0u64;2];let code=p::retail_msaa_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u32_at(b,16),u64_at(b,20),&mut out);result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        74 if b.len()==28=>{let mut out=0;let code=p::retail_msaa_create(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u32_at(b,16),u64_at(b,20),None,&mut out);result(code,out.to_le_bytes().to_vec())},
        74 if b.len()==44=>{let mut out=0;let code=p::retail_msaa_create(id,u32_at(b,16),u32_at(b,20),u32_at(b,24),u32_at(b,28),u32_at(b,32),u64_at(b,36),Some((u64_at(b,0),u64_at(b,8))),&mut out);result(code,out.to_le_bytes().to_vec())},
        53 if b.len()==12=>{let mut out=[0u64;2];let code=unsafe{p::wh_native_image_requirements_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),out.as_mut_ptr())};result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        53 if b.len()==16=>{let mut out=[0u64;2];let code=unsafe{p::wh_native_image_requirements_usage_v2(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),out.as_mut_ptr())};result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        53 if b.len()==24=>{let mut out=[0u64;2];let code=p::retail_small_image_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,8),u32_at(b,12),u64_at(b,16),&mut out);result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        53 if b.len()==28=>{let mut out=[0u64;2];let code=p::retail_array_requirements(id,u32_at(b,0),u32_at(b,4),u32_at(b,24),u32_at(b,8),u32_at(b,12),u64_at(b,16),&mut out);result(code,out.into_iter().flat_map(u64::to_le_bytes).collect())},
        54 if b.len()==8=>{let mut h=0;let code=unsafe{p::wh_native_image_heap_create_v2(id,u64_at(b,0),&mut h)};result(code,h.to_le_bytes().to_vec())},
        55 if b.len()==8=>result(p::wh_native_image_heap_destroy_v2(id,u64_at(b,0)),vec![]),
        56 if b.len()==28=>{let mut h=0;let code=unsafe{p::wh_native_image_placed_create_v2(id,u64_at(b,0),u64_at(b,8),u32_at(b,16),u32_at(b,20),u32_at(b,24),&mut h)};result(code,h.to_le_bytes().to_vec())},
        56 if b.len()==32=>{let mut h=0;let code=unsafe{p::wh_native_image_placed_usage_v2(id,u64_at(b,0),u64_at(b,8),u32_at(b,16),u32_at(b,20),u32_at(b,24),u32_at(b,28),&mut h)};result(code,h.to_le_bytes().to_vec())},
        56 if b.len()==40=>{let mut h=0;let code=p::retail_small_image_create(id,u32_at(b,16),u32_at(b,20),u32_at(b,24),u32_at(b,28),u64_at(b,32),Some((u64_at(b,0),u64_at(b,8))),&mut h);result(code,h.to_le_bytes().to_vec())},
        56 if b.len()==44=>{let mut h=0;let code=p::retail_array_create(id,u32_at(b,16),u32_at(b,20),u32_at(b,40),u32_at(b,24),u32_at(b,28),u64_at(b,32),Some((u64_at(b,0),u64_at(b,8))),&mut h);result(code,h.to_le_bytes().to_vec())},
        57 if b.len()==24=>{let mut h=0;let code=unsafe{p::wh_native_tile_view_create_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),&mut h)};result(code,h.to_le_bytes().to_vec())},
        58 if b.len()>8&&b.len()<=8+64*32&&(b.len()-8)%32==0=>result(unsafe{p::wh_native_sparse_regions_v2(id,u64_at(b,0),b[8..].as_ptr(),b.len()-8)},vec![]),
        44 if b.len()==24=>{let mut table=0;let code=unsafe{p::wh_native_table_snapshot_v2(id,u64_at(b,0),u64_at(b,8),u64_at(b,16),&mut table)};result(code,table.to_le_bytes().to_vec())},
        113 if !b.is_empty()&&b.len()<=1024*1024=>{
            let mut profile=[0u32;64];let code=p::retail_constant_profile(id,b,&mut profile);
            result(code,profile.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        63 if !b.is_empty()&&b.len()<=1024*1024=>{let mut layout=[0u32;32];let code=p::retail_root_profile(id,b,&mut layout);result(code,layout.iter().flat_map(|v|v.to_le_bytes()).collect())},
        41 if !b.is_empty()&&b.len()<=1024*1024=>{let mut layout=vec![0u8;128];let code=unsafe{p::wh_native_inline_layout_v2(id,b.as_ptr(),b.len(),layout.as_mut_ptr())};result(code,layout)},
        40 if !b.is_empty()&&b.len()%56==0&&b.len()<=6464*56=>result(unsafe{p::wh_native_ordered_batch_v2(id,b.as_ptr(),b.len())},vec![]),
        38 if !b.is_empty()&&b.len()%24==0&&b.len()<=64*24=>result(unsafe{p::wh_native_compute_batch_v2(id,b.as_ptr(),b.len())},vec![]),
        59 if !b.is_empty()&&b.len()%56==0&&b.len()<=6464*56=>{
            let mut ticket=0;
            let code=unsafe{p::wh_native_ordered_compute_async_v2(id,b.as_ptr(),b.len(),&mut ticket)};
            result(code,ticket.to_le_bytes().to_vec())
        },
        // Arena access is serialized by the authenticated request/reply
        // stream. No addresses from the PE process enter Vulkan.
        30|31 if b.len()==20=>{
            let buffer=u64_at(b,0);let offset=u64_at(b,8);let n=u32_at(b,16) as usize;
            if n==0||n>MAX{return Err(INVALID);}
            // Keep a private staging copy: rejected readbacks must not
            // modify shared guest memory, and uploads must not borrow a
            // concurrently writable mapping as an immutable Rust slice.
            try_resize(scratch,n)?;
            let data=&mut scratch[..];
            if op==30{
                arena.read_exact_at(data,0).map_err(|_|BACKEND)?;
                let code=unsafe{p::wh_native_buffer_write_v2(id,buffer,offset,data.as_ptr(),n)};
                if code!=0{return Err(code);}
            }else{
                let code=unsafe{p::wh_native_buffer_read_v2(id,buffer,offset,data.as_mut_ptr(),n)};
                if code!=0{return Err(code);}
                arena.write_all_at(data,0).map_err(|_|BACKEND)?;
            }
            println!("V06M ARENA {} bytes={n}",if op==30{"UPLOAD"}else{"READBACK"});
            Ok(vec![])
        },
        _=>Err(INVALID)
    }
}
fn reply(stream:&mut impl Write,r:Reply)->io::Result<()>{
    let (status,data)=match r{Ok(data)=>(0,data),Err(code)=>(code,vec![])};
    // Most control replies are empty, a handle, or a small metadata record.
    // Send their entire frame in one write_all; keep bulk data copy-free.
    let mut frame=[0u8;264];
    frame[..4].copy_from_slice(&status.to_le_bytes());
    frame[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    if data.len()<=256{
        frame[8..8+data.len()].copy_from_slice(&data);
        stream.write_all(&frame[..8+data.len()])
    }else{
        stream.write_all(&frame[..8])?;
        stream.write_all(&data)
    }
}
fn trim_scratch(buffer:&mut Vec<u8>){
    if buffer.capacity()>SCRATCH_RETAIN{*buffer=Vec::new();}
}
#[cfg(test)]
mod transport_tests{
    use super::*;
    #[derive(Default)]
    struct ShortWriter{bytes:Vec<u8>,calls:usize}
    impl Write for ShortWriter{
        fn write(&mut self,bytes:&[u8])->io::Result<usize>{
            self.calls+=1;
            let n=bytes.len().min(7);
            self.bytes.extend_from_slice(&bytes[..n]);Ok(n)
        }
        fn flush(&mut self)->io::Result<()>{Ok(())}
    }
    #[test]fn exact_frames_with_short_writes(){
        for n in [0,8,128,256,257,4096]{
            let payload:Vec<u8>=(0..n).map(|i|(i%251) as u8).collect();
            let mut writer=ShortWriter::default();
            reply(&mut writer,Ok(payload.clone())).unwrap();
            assert_eq!(&writer.bytes[..4],&0i32.to_le_bytes());
            assert_eq!(&writer.bytes[4..8],&(n as u32).to_le_bytes());
            assert_eq!(&writer.bytes[8..],payload);
        }
        let mut writer=ShortWriter::default();
        reply(&mut writer,Err(INVALID)).unwrap();
        assert_eq!(writer.bytes,[255,255,255,255,0,0,0,0]);
    }
    #[test]fn fallible_resize_preserves_state_on_failure(){
        let mut buffer=vec![7,8,9];
        assert_eq!(try_resize(&mut buffer,usize::MAX),Err(SIZE));
        assert_eq!(buffer,[7,8,9]);
        try_resize(&mut buffer,5).unwrap();
        assert_eq!(buffer,[7,8,9,0,0]);
        try_resize(&mut buffer,2).unwrap();
        assert_eq!(buffer,[7,8]);
        assert_eq!(zeroed(4).unwrap(),[0,0,0,0]);
    }
    #[test]
    #[ignore="requires Vulkan 1.3 and the validation layer"]
    fn queue_timestamp_frequency_wire_vulkan(){
        let mut session=Session{id:None};
        let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        assert_eq!(call(82,&[]),Err(INVALID));
        call(1,&0u32.to_le_bytes()).unwrap();
        assert_eq!(call(82,&[0]),Err(INVALID));
        let first=call(82,&[]).unwrap();
        assert_eq!(first.len(),8);assert!(u64_at(&first,0)>0);
        assert_eq!(call(82,&[]).unwrap(),first);
        call(2,&[]).unwrap();
        assert_eq!(call(82,&[]),Err(INVALID));
    }
    #[test]
    #[ignore="requires Vulkan 1.3 and the validation layer"]
    fn queue_clock_calibration_wire_vulkan(){
        let mut session=Session{id:None};
        let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        assert_eq!(call(85,&[]),Err(INVALID));
        call(1,&0u32.to_le_bytes()).unwrap();
        assert_eq!(call(85,&[0]),Err(INVALID));
        match call(85,&[]){
            Ok(first)=>{
                assert_eq!(first.len(),24);
                let second=call(85,&[]).unwrap();assert_eq!(second.len(),24);
                assert!(u64_at(&first,8)>0&&u64_at(&second,8)>=u64_at(&first,8));
                println!("V07 CLOCK_CALIBRATION_WIRE PASS deviation_ns={}",u64_at(&second,16));
            },
            Err(-5)=>{
                assert_eq!(call(85,&[]),Err(-5));
                println!("V07 CLOCK_CALIBRATION_WIRE UNSUPPORTED");
            },
            Err(e)=>panic!("unexpected calibration error {e}"),
        }
        assert!(u64_at(&call(82,&[]).unwrap(),0)>0);
        call(2,&[]).unwrap();
        assert_eq!(call(85,&[]),Err(INVALID));
    }
    #[test]
    #[ignore="requires Vulkan 1.3 and the validation layer"]
    fn ordered_timestamp_wire_vulkan(){
        let mut session=Session{id:None};
        let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        let wire=|rows:&[[u64;7]]|rows.iter().flatten().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let query=|heap:u64,index:u64|[83,heap,index,0,0,0,0];
        let resolve=|heap:u64,first:u64,count:u64,buf:u64,off:u64|[84,heap,first,count,buf,off,0];
        call(1,&0u32.to_le_bytes()).unwrap();
        let heap=u64_at(&call(65,&[1u32,2,0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>()).unwrap(),0);
        let buf=u64_at(&call(10,&64u64.to_le_bytes()).unwrap(),0);
        let src=u64_at(&call(10,&64u64.to_le_bytes()).unwrap(),0);
        let mut upload=src.to_le_bytes().to_vec();upload.extend(0u64.to_le_bytes());upload.extend([0x5a;64]);
        call(11,&upload).unwrap();
        let mut upload=buf.to_le_bytes().to_vec();upload.extend(0u64.to_le_bytes());upload.extend([0xa7;64]);
        call(11,&upload).unwrap();
        let read=|id:u64|{let mut b=id.to_le_bytes().to_vec();b.extend(0u64.to_le_bytes());b.extend(64u32.to_le_bytes());b};
        assert_eq!(call(40,&wire(&[resolve(heap,0,1,buf,0)])),Err(INVALID));
        assert_eq!(call(40,&wire(&[query(heap,0),resolve(heap,0,2,buf,0)])),Err(INVALID));
        assert_eq!(call(40,&wire(&[resolve(heap,0,1,buf,0)])),Err(INVALID));
        assert_eq!(call(12,&read(buf)).unwrap(),vec![0xa7;64]);
        let copy=[16,src,0,buf,32,16,0];
        let seq=[query(heap,0),copy,query(heap,1),resolve(heap,0,2,buf,0)];
        let before=call(4,&[]).unwrap();
        assert_eq!(call(86,&wire(&seq)),Ok(vec![]));
        assert_eq!(call(4,&[]).unwrap(),before);
        assert_eq!(call(12,&read(buf)).unwrap(),vec![0xa7;64]);
        assert_eq!(call(40,&wire(&[resolve(heap,0,1,buf,0)])),Err(INVALID));
        assert_eq!(call(86,&wire(&[query(heap,0),resolve(heap,0,2,buf,0)])),Err(INVALID));
        assert_eq!(call(86,&wire(&[query(heap,0),resolve(heap,0,1,buf,0),[16,src,0,buf,64,8,0]])),Err(INVALID));
        assert_eq!(call(86,&wire(&[query(heap,0),[38,1,2,0,0,0,0]])),Err(INVALID));
        assert_eq!(call(86,&[0;55]),Err(INVALID));
        assert_eq!(call(4,&[]).unwrap(),before);
        call(40,&wire(&seq)).unwrap();
        let first=call(12,&read(buf)).unwrap();
        assert_eq!(&first[16..32],&[0xa7;16]);assert_eq!(&first[32..48],&[0x5a;16]);
        assert_eq!(&first[48..],&[0xa7;16]);
        call(40,&wire(&[resolve(heap,0,2,buf,16)])).unwrap();
        let second=call(12,&read(buf)).unwrap();assert_eq!(&second[..16],&second[16..32]);
        assert_eq!(call(40,&wire(&[resolve(heap,0,2,buf,56)])),Err(INVALID));
        assert_eq!(call(40,&wire(&[resolve(heap,0,2,buf,1)])),Err(INVALID));
        assert_eq!(call(40,&wire(&[query(heap,2)])),Err(INVALID));
        assert_eq!(call(59,&wire(&[query(heap,0)])),Err(INVALID));
        call(40,&wire(&[query(heap,0),resolve(heap,0,1,buf,0)])).unwrap();
        call(66,&heap.to_le_bytes()).unwrap();
        assert_eq!(call(40,&wire(&[query(heap,0)])),Err(INVALID));
        call(15,&src.to_le_bytes()).unwrap();call(15,&buf.to_le_bytes()).unwrap();
        call(2,&[]).unwrap();
        println!("V07 ORDERED_TIMESTAMP_WIRE PASS mixed_copy=1 reuse=1 invalid_rejected=8 preflight=1 side_effect_free=1");
    }
    #[test]
    #[ignore="requires Vulkan 1.3 and the validation layer"]
    fn ordered_dword_write_wire_vulkan(){
        let mut session=Session{id:None};
        let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        let wire=|rows:&[[u64;7]]|rows.iter().flatten().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let write=|id:u64,off:u64,value:u64|[87,id,off,value,0,0,0];
        let read=|id:u64|{let mut b=id.to_le_bytes().to_vec();b.extend(0u64.to_le_bytes());b.extend(64u32.to_le_bytes());b};
        call(1,&0u32.to_le_bytes()).unwrap();
        let dst=u64_at(&call(10,&64u64.to_le_bytes()).unwrap(),0);
        let src=u64_at(&call(10,&64u64.to_le_bytes()).unwrap(),0);
        for id in [dst,src]{
            let mut upload=id.to_le_bytes().to_vec();upload.extend(0u64.to_le_bytes());upload.extend([0xa7;64]);
            call(11,&upload).unwrap();
        }
        let before=call(4,&[]).unwrap();
        let seq=[write(src,4,0x11223344),[16,src,4,dst,8,4,0],write(src,4,0x55667788),[16,src,4,dst,12,4,0],write(dst,60,0)];
        assert_eq!(call(86,&wire(&seq)),Ok(vec![]));
        assert_eq!(call(4,&[]).unwrap(),before);
        assert_eq!(call(12,&read(dst)).unwrap(),vec![0xa7;64]);
        for bad in [write(dst,1,1),write(dst,64,1),write(dst,u64::MAX-3,1),write(dst,0,1u64<<32),write(0,0,1),[87,dst,0,1,1,0,0]]{
            let invalid=[write(dst,0,1),bad];
            assert_eq!(call(86,&wire(&invalid)),Err(INVALID));
            assert_eq!(call(40,&wire(&invalid)),Err(INVALID));
        }
        assert_eq!(call(59,&wire(&seq)),Err(INVALID));
        assert_eq!(call(4,&[]).unwrap(),before);
        assert_eq!(call(12,&read(dst)).unwrap(),vec![0xa7;64]);
        call(40,&wire(&seq)).unwrap();
        let mut expected=vec![0xa7;64];
        expected[8..12].copy_from_slice(&0x11223344u32.to_le_bytes());
        expected[12..16].copy_from_slice(&0x55667788u32.to_le_bytes());
        expected[60..64].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(call(12,&read(dst)).unwrap(),expected);
        call(15,&src.to_le_bytes()).unwrap();call(15,&dst.to_le_bytes()).unwrap();
        assert_eq!(call(40,&wire(&[write(dst,0,1)])),Err(INVALID));
        call(2,&[]).unwrap();
        println!("V07 ORDERED DWORD WRITE PASS exact=3 invalid=6 guards=1 ordering=1 preflight=1 stale=1");
    }
    #[test]
    #[ignore="requires Vulkan 1.3 and the validation layer"]
    fn retail_line_wire_vulkan(){
        let mut session=Session{id:None};
        let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        let words=|v:&[u32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        call(1,&0u32.to_le_bytes()).unwrap();
        let shape=words(&[256,1,29,0,4096,0,1,1,1]);
        let req=call(53,&shape).unwrap();assert_eq!(u64_at(&req,8),4096);
        let mut invalid=shape.clone();invalid[28]=7;
        assert_eq!(call(20,&invalid),Err(INVALID));assert_eq!(call(53,&invalid),Err(INVALID));
        let id=call(20,&shape).unwrap();
        let mut srv=id.clone();srv.extend(words(&[1,29,5768,8,0,1,0,1]));
        let mut key=call(61,&srv).unwrap();assert_eq!(u32_at(&key,12)>>28,8);
        key.extend(1u32.to_le_bytes());
        assert_eq!(call(62,&key).unwrap(),id);
        call(22,&id).unwrap();assert_eq!(call(62,&key),Err(INVALID));
        for requested in [0u64,4096] {
            let mut linear=words(&[256,1,1,29,2,1,0x300000]);
            linear.extend(requested.to_le_bytes());
            let req=call(75,&linear).unwrap();
            assert_eq!((u64_at(&req,0),u64_at(&req,8)),(1024,requested.max(256)));
            let id=call(76,&linear).unwrap();
            let pattern:Vec<_>=(0..1024).map(|i|((i*37+i/11+requested/256)%251) as u8).collect();
            let mut upload=id.clone();upload.extend(&pattern);
            call(77,&upload).unwrap();
            let mut readback=id.clone();readback.resize(1032,0xa7);
            assert_eq!(call(78,&readback).unwrap(),pattern);
            call(22,&id).unwrap();
            assert_eq!(call(78,&readback),Err(INVALID));
        }
        call(2,&[]).unwrap();
    }
    #[test]
    #[ignore="requires Vulkan 1.3, the validation layer and glslc"]
    fn immutable_image_tables_wire_vulkan(){
        use std::{fs,process::{Command,Stdio}};
        use sha2::{Digest,Sha256};
        let words=|v:&[u32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let wide=|v:&[u64]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let fixture=b"public synthetic float image table";
        let space=std::env::var("WH_TEST_IMAGE_SPACE").ok().map(|s|s.parse::<u32>().unwrap()).unwrap_or(1);
        assert!(space<=1);
        let rts=words(&[1,1,24,0,0,0,0,0,36,2,44,0,1,3,space,2,1,1,5,space,0]);
        let mut root=b"DXBC".to_vec();root.resize(20,0);
        root.extend(words(&[1,44+rts.len() as u32,1,36]));root.extend(b"RTS0");
        root.extend(words(&[rts.len() as u32]));root.extend(rts);
        if std::env::var_os("WH_TEST_IMAGE_CHILD").is_none(){
            // Run with process-local package paths even under parallel cargo test.
            let dir=std::env::temp_dir().join(format!("wh-public-image-table-{}",std::process::id()));
            fs::create_dir(&dir).unwrap();
            let mut compiler=Command::new("glslc").args(["-fshader-stage=compute","-o","-","-"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let source=r#"#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(local_size_x=1) in;
layout(set=1,binding=3) uniform texture2D src;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
void main(){ivec2 x=ivec2(gl_GlobalInvocationID.xy);imageStore(dst,x,texelFetch(src,x,0)*2.0+1.0);}
"#.replace("set=1",&format!("set={space}"));
            compiler.stdin.take().unwrap().write_all(source.as_bytes()).unwrap();
            let compiled=compiler.wait_with_output().unwrap();assert!(compiled.status.success());
            let spv=compiled.stdout;
            let mut pkg=b"WHCSO1\0\0".to_vec();
            pkg.extend(words(&[1,root.len() as u32,fixture.len() as u32,spv.len() as u32,2]));
            pkg.extend(&root);pkg.extend(fixture);pkg.extend(&spv);pkg.extend(words(&[space,3,0,space,1029,1]));
            let hash=|bytes:&[u8]|Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect::<String>();
            let meta=serde_json::json!([{"index":0,"root_sha256":hash(&root),"shader_sha256":hash(fixture),
                "normalized_spirv_sha256":hash(&spv),"physical_resources":[
                {"set":space,"register":3,"kind":0,"normalized_binding":3,"byte_offset":64},
                {"set":space,"register":5,"kind":1,"normalized_binding":1029,"byte_offset":0}],"bindings":[
                {"set":space,"binding":3,"kind":"sampled_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Unknown"},
                {"set":space,"binding":1029,"kind":"storage_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Rgba32f"}]}]);
            fs::write(dir.join("public.pkg"),&pkg).unwrap();
            fs::write(dir.join("public.json"),meta.to_string()).unwrap();
            let child=Command::new(std::env::current_exe().unwrap())
                .args(["--exact","transport_tests::immutable_image_tables_wire_vulkan","--ignored","--nocapture"])
                .env("WH_TEST_IMAGE_CHILD","1").env("WH_TEST_IMAGE_SPACE",space.to_string()).env("WORMHOLE_NATIVE_RETAIL_COMPUTE",dir.join("public.pkg"))
                .env("WORMHOLE_NATIVE_RETAIL_BINDINGS",dir.join("public.json")).status().unwrap();
            fs::remove_dir_all(&dir).unwrap();assert!(child.success());return;
        }
        let mut session=Session{id:None};let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        call(1,&words(&[0])).unwrap();
        let mut request=words(&[root.len() as u32,fixture.len() as u32]);request.extend(root);request.extend(fixture);
        let pipeline=call(71,&request).unwrap();assert_eq!(call(79,&pipeline).unwrap(),words(&[4,1]));
        assert_eq!(call(87,&pipeline).unwrap(),words(&[4,1,0]));assert!(call(87,&pipeline[..7]).is_err());
        let mut images=Vec::new();let mut keys=Vec::new();
        for flags in [0,4,0,4]{
            let image=call(20,&words(&[8,2,2,flags])).unwrap();
            let mut view=image.clone();view.extend(words(&[if flags==0{1}else{2},2,5768,9,0,1,0,1]));
            keys.push(call(61,&view).unwrap());images.push(u64_at(&image,0));
        }
        let buffer=u64_at(&call(10,&wide(&[1024])).unwrap(),0);
        let values=(0..256).map(|i|(i as f32)-30.0).collect::<Vec<_>>();
        let mut write=wide(&[buffer,0]);write.extend(values.iter().flat_map(|v|v.to_le_bytes()));
        call(11,&write).unwrap();
        let mut table=pipeline.clone();table.extend(&keys[1]);table.extend([0;32]);table.extend(&keys[0]);
        let first=u64_at(&call(80,&table).unwrap(),0);
        table[8..40].copy_from_slice(&keys[3]);table[72..104].copy_from_slice(&keys[2]);
        let second=u64_at(&call(80,&table).unwrap(),0);
        table[72..104].fill(0);assert!(call(80,&table).is_err());
        assert!(call(80,&table[..72]).is_err());assert!(call(37,&pipeline).is_err());
        assert!(call(22,&wide(&[images[0]])).is_err());
        let dispatch_row=|id,x|wide(&[79,id,x,2,1,0,0]);
        assert!(call(40,&dispatch_row(first,8)).is_err());
        let upload:Vec<_>=images.iter().enumerate().flat_map(|(i,&id)|wide(&[4,id,buffer,256*i as u64,128,0])).collect();
        call(21,&upload).unwrap();
        assert!(call(40,&dispatch_row(first,0)).is_err());
        let mut ordered=dispatch_row(first,8);ordered.extend(wide(&[60,0,0,0,0,0,0]));ordered.extend(dispatch_row(second,8));
        call(40,&ordered).unwrap();
        for (src,dst) in [(0,1),(2,3)]{
            call(21,&wide(&[2,images[dst],buffer,256*dst as u64,128,0])).unwrap();
            let mut read=wide(&[buffer,256*dst as u64]);read.extend(words(&[256]));
            let expected:Vec<_>=values[64*src..64*(src+1)].iter().flat_map(|v|(v*2.0+1.0).to_le_bytes()).collect();
            assert_eq!(call(12,&read).unwrap(),expected);
        }
        for snapshot in [first,second]{
            call(81,&wide(&[snapshot])).unwrap();assert!(call(40,&dispatch_row(snapshot,8)).is_err());
        }
        for id in images{call(22,&wide(&[id])).unwrap();}
        table[72..104].copy_from_slice(&keys[2]);assert!(call(80,&table).is_err());
        call(37,&pipeline).unwrap();call(15,&wide(&[buffer])).unwrap();call(2,&[]).unwrap();
        println!("V07 IMMUTABLE_IMAGE_TABLES PASS space={space} snapshots=2 dispatches=2 exact_readback=1 stale_rejected=1");
    }
    #[test]fn scratch_retention_bound(){
        let mut buffer=vec![7;4096];let cap=buffer.capacity();
        trim_scratch(&mut buffer);assert_eq!(buffer.capacity(),cap);
        buffer.resize(SCRATCH_RETAIN+1,9);
        trim_scratch(&mut buffer);assert_eq!(buffer.capacity(),0);
    }
}
// Opt-in local capture of original pipeline creation requests only.
// Never capture credentials, asset uploads, GPU memory, or live handles.
// A capture is not a translation or gameplay receipt.
struct PipelineCapture {
    dir:std::path::PathBuf,
    seen:std::collections::BTreeSet<String>,
    bytes:usize,
    disabled:bool,
}
impl PipelineCapture{
    const LIMIT:usize=256*1024*1024;
    const COUNT:usize=4096;
    fn from_env()->io::Result<Option<Self>>{
        use std::os::unix::fs::{DirBuilderExt,PermissionsExt};
        let Some(root)=std::env::var_os("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR")else{return Ok(None);};
        let root=std::path::PathBuf::from(root);
        let meta=std::fs::symlink_metadata(&root)?;
        if !root.is_absolute()||!meta.file_type().is_dir()||meta.permissions().mode()&0o077!=0{
            return Err(io::Error::other("pipeline capture needs an existing absolute private directory (0700)"));
        }
        let dir=root.join(format!("session-{}",std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Some(Self{dir,seen:Default::default(),bytes:0,disabled:false}))
    }
    fn eligible(op:u32)->bool{matches!(op,23|35|39|67|71|93|100|102|104|107|112)}
    fn record(&mut self,mask:u32,op:u32,body:&[u8])->io::Result<Option<String>>{
        use sha2::{Digest,Sha256};
        if self.disabled||!Self::eligible(op)||body.is_empty()||body.len()>3*1024*1024+4096{return Ok(None);}
        let mut header=Vec::with_capacity(20);
        header.extend(b"WHPC1\0\0\0");header.extend(mask.to_le_bytes());header.extend(op.to_le_bytes());header.extend((body.len() as u32).to_le_bytes());
        let mut digest=Sha256::new();digest.update(&header);digest.update(body);
        let hash:String=digest.finalize().iter().map(|b|format!("{b:02x}")).collect();
        if self.seen.contains(&hash){return Ok(Some(hash));}
        let size=header.len()+body.len();
        if self.seen.len()>=Self::COUNT||self.bytes.checked_add(size).is_none_or(|n|n>Self::LIMIT){
            self.disabled=true;
            eprintln!("TITLE PIPELINE_CAPTURE_LIMIT unique={} bytes={}",self.seen.len(),self.bytes);
            return Ok(None);
        }
        // Persist before executing so even a fatal pipeline error remains
        // reproducible. A partial write is never published as a .whpc file.
        let temp=self.dir.join(format!("{hash}.partial"));
        let target=self.dir.join(format!("{hash}.whpc"));
        let write=(||->io::Result<()>{
            let mut file=OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
            file.write_all(&header)?;file.write_all(body)?;file.sync_all()?;
            std::fs::rename(&temp,&target)?;
            Ok(())
        })();
        if let Err(e)=write{let _=std::fs::remove_file(&temp);return Err(e);}
        self.seen.insert(hash.clone());self.bytes+=size;
        Ok(Some(hash))
    }
}
fn serve(mut stream:TcpStream,token:[u8;32],dir:&[u8],arena:&File)->io::Result<()>{
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    let mut hello=[0;36];stream.read_exact(&mut hello)?;
    let mut diff=0u8;for (a,b) in hello[4..].iter().zip(token){diff|=*a^b;}
    if &hello[..4]!=b"WHR2"||diff!=0{reply(&mut stream,Err(INVALID))?;return Err(io::Error::other("authentication rejected"));}
    reply(&mut stream,Ok(vec![]))?;
    let mut session=Session{id:None};
    let mut capture=PipelineCapture::from_env()?;
    let mut session_mask=None;
    let mut requests=0u64;
    let diagnostics=std::env::var("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS").as_deref()==Ok("1");
    let mut first_rejection=false;
    let runtime=std::env::var_os("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB").is_some();
    let mut body=Vec::new();let mut scratch=Vec::new();
    loop{
        let mut head=[0;8];
        // In runtime mode a quiet guest may be compiling shaders or loading assets.
        // Bound partially delivered frames, not the idle time between requests.
        if runtime{stream.set_read_timeout(None)?;}
        match stream.read(&mut head[..1])?{0=>break,1=>{},_=>unreachable!()}
        if runtime{stream.set_read_timeout(Some(Duration::from_secs(30)))?;}
        stream.read_exact(&mut head[1..])?;
        let op=u32_at(&head,0);let n=u32_at(&head,4) as usize;
        if n>MAX+16||(!runtime&&requests>=4096){reply(&mut stream,Err(INVALID))?;return Err(io::Error::other("frame limit"));}
        if try_resize(&mut body,n).is_err(){
            // The body is still unread; terminate rather than misinterpret it
            // as another request after reporting resource exhaustion.
            reply(&mut stream,Err(SIZE))?;
            return Err(io::Error::other("request allocation failed"));
        }
        stream.read_exact(&mut body)?;
        let captured=if let (Some(c),Some(mask))=(&mut capture,session_mask){
            match c.record(mask,op,&body){
                Ok(hash)=>hash,
                Err(e)=>{eprintln!("TITLE PIPELINE_CAPTURE_ERROR {e}");c.disabled=true;None}
            }
        }else{None};
        let r=dispatch(&mut session,dir,arena,op,&body,&mut scratch);
        if r.is_ok()&&op==1&&body.len()==4{session_mask=Some(u32_at(&body,0));}
        if r.is_ok()&&op==2{session_mask=None;}
        if let Some(hash)=captured{
            let status=r.as_ref().map_or_else(|e|*e,|_|0);
            println!("TITLE PIPELINE_CAPTURE sha256={hash} opcode={op} status={status}");
        }
        trim_scratch(&mut body);trim_scratch(&mut scratch);
        let fatal=matches!(&r,Err(BACKEND|-4));
        // Record only control metadata, not request payloads or credentials.
        // A nonfatal rejection can be an intentional probe, not the blocker.
        if diagnostics {
            if let Err(code)=&r{
                if !first_rejection{
                    eprintln!("MVP RPC FIRST REJECTION request={} opcode={op} status={code}",requests+1);
                    first_rejection=true;
                }
                if fatal{eprintln!("MVP RPC FATAL request={} opcode={op} status={code}",requests+1);}
            }
        }
        reply(&mut stream,r)?;
        requests=requests.checked_add(1).ok_or_else(||io::Error::other("request counter overflow"))?;
        if fatal{return Err(io::Error::other("provider failure"));}
    }
    if session.id.is_some(){return Err(io::Error::other("peer disconnected with live session"));}
    println!("V06E HOST PASS requests={requests}");
    Ok(())
}
struct ArenaCleanup(std::path::PathBuf);
impl Drop for ArenaCleanup{fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
fn run()->std::result::Result<(),Box<dyn std::error::Error>>{
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    if let [flag,package,mapping]=args.as_slice(){
        if flag=="--graphics-argument-module"{
            return wormhole_vulkan::host::graphics_argument_module(package.to_str().ok_or("invalid stage")?,Path::new(mapping));
        }
        if flag=="--graphics-argument-preflight"{
            return wormhole_vulkan::host::graphics_argument_preflight(Path::new(package),Path::new(mapping));
        }
    }
    if let [flag,root,vs,ps,vspv,pspv]=args.as_slice(){
        if flag=="--graphics-pair-preflight"{
            return wormhole_vulkan::host::graphics_pair_preflight(Path::new(root),Path::new(vs),Path::new(ps),Path::new(vspv),Path::new(pspv));
        }
    }
    if let [flag,request,vs,ps,semantic]=args.as_slice(){
        if flag=="--graphics-pair-pipeline"{
            return wormhole_vulkan::host::graphics_pair_pipeline_preflight(Path::new(request),Path::new(vs),Path::new(ps),
                if semantic=="-"{None}else{Some(Path::new(semantic))});
        }
    }
    if args.len()!=2{return Err("usage: native-host READY_FILE ABSOLUTE_SHADER_DIR | --graphics-argument-module VS_OR_PS MODULE | --graphics-argument-preflight ABSOLUTE_PACKAGE MAPPING | --graphics-pair-preflight ROOT VS PS VS_SPV PS_SPV | --graphics-pair-pipeline PROFILE_REQUEST VS_SPV PS_SPV SEMANTIC_MAP_OR_DASH".into());}
    let path=Path::new(&args[1]);let dir=path.to_str().ok_or("shader directory must be UTF-8")?;
    if !path.is_absolute()||!path.is_dir(){return Err("invalid shader directory".into());}
    let mut token=[0;32];File::open("/dev/urandom")?.read_exact(&mut token)?;
    let listener=TcpListener::bind(("127.0.0.1",0))?;
    listener.set_nonblocking(true)?;
    let port=listener.local_addr()?.port();
    let hex:String=token.iter().map(|b|format!("{b:02x}")).collect();
    let arena_path=Path::new(&args[0]).with_extension("arena");
    let arena=OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(&arena_path)?;
    arena.set_len(MAX as u64)?;
    let _arena_cleanup=ArenaCleanup(arena_path);
    let mut ready=OpenOptions::new().write(true).create_new(true).mode(0o600).open(&args[0])?;
    writeln!(ready,"{port} {hex}")?;ready.sync_all()?;drop(ready);
    let start=Instant::now();
    loop{
        match listener.accept(){
            Ok((stream,_))=>{stream.set_nonblocking(false)?;serve(stream,token,dir.as_bytes(),&arena)?;break;},
            Err(e) if e.kind()==io::ErrorKind::WouldBlock&&start.elapsed()<Duration::from_secs(60)=>std::thread::sleep(Duration::from_millis(20)),
            Err(e)=>return Err(e.into())
        }
    }
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("V06E HOST FAIL: {e}");std::process::exit(1);}}
