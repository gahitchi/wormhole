// SPDX-License-Identifier: GPL-3.0-only
//! V06E: single authenticated loopback peer, bounded little-endian frames.
//! All GPU work is performed by the native Linux provider, not Wine D3D12.
use std::{io::{self,Read,Write},net::{TcpListener,TcpStream},fs::{File,OpenOptions},
    os::unix::fs::{OpenOptionsExt,FileExt},path::Path,time::{Duration,Instant}};
use wormhole_vulkan::provider as p;
const MAX:usize=16*1024*1024;
const SCRATCH_RETAIN:usize=1024*1024;
const INVALID:i32=-1;
const BACKEND:i32=-3;
type Reply=std::result::Result<Vec<u8>,i32>;

struct Session{ id:Option<u64> }
impl Drop for Session{fn drop(&mut self){if let Some(id)=self.id.take(){let _=p::wh_native_close_v2(id);}}}
fn u64_at(b:&[u8],i:usize)->u64{u64::from_le_bytes(b[i..i+8].try_into().unwrap())}
fn u32_at(b:&[u8],i:usize)->u32{u32::from_le_bytes(b[i..i+4].try_into().unwrap())}
fn result(code:i32,data:Vec<u8>)->Reply{if code==0{Ok(data)}else{Err(code)}}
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
        2 if b.is_empty()=>{s.id=None;result(p::wh_native_close_v2(id),vec![])},
        3 if (16..=4+wormhole_vulkan::commands::MAX_INPUT).contains(&b.len())=>{
            let n=u32_at(b,0) as usize;if n==0||n>MAX{return Err(INVALID);}
            let mut out=vec![0;n];
            let code=unsafe{p::wh_native_submit_v2(id,b[4..].as_ptr(),b.len()-4,out.as_mut_ptr(),n)};
            result(code,out)
        },
        4 if b.is_empty()=>{let mut t=0;let code=unsafe{p::wh_native_timeline_v2(id,&mut t)};result(code,t.to_le_bytes().to_vec())},
        5 if b.is_empty() => result(p::require_discrete_heaps(id), vec![]),
        10 if b.len()==8=>{let mut buf=0;let code=unsafe{p::wh_native_buffer_create_v2(id,u64_at(b,0),&mut buf)};result(code,buf.to_le_bytes().to_vec())},
        11 if (17..=16+MAX).contains(&b.len())=>result(unsafe{p::wh_native_buffer_write_v2(id,u64_at(b,0),u64_at(b,8),b[16..].as_ptr(),b.len()-16)},vec![]),
        12 if b.len()==20=>{
            let n=u32_at(b,16) as usize;if n==0||n>MAX{return Err(INVALID);}
            let mut out=vec![0;n];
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
        69 if (4104..=64*32768+8).contains(&b.len())&&(b.len()-8)%4096==0=>result(p::retail_xg_upload(id,u64_at(b,0),&b[8..]),vec![]),
        70 if b.len()==8||((4104..=64*32768+8).contains(&b.len())&&(b.len()-8)%4096==0)=>{let mut out=vec![0;if b.len()==8{32768}else{b.len()-8}];let code=p::retail_xg_read(id,u64_at(b,0),&b[8..],&mut out);result(code,out)},
        79 if b.len()==8=>{
            let mut out=[0;2];let code=p::retail_image_masks(id,u64_at(b,0),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        80 if (40..=1032).contains(&b.len())&&(b.len()-8)%32==0=>{
            let table:Vec<_>=b[8..].chunks_exact(32).map(|v|std::array::from_fn(|i|u32_at(v,i*4))).collect();
            let mut out=0;let code=p::retail_capture_images(id,u64_at(b,0),&table,&mut out);result(code,out.to_le_bytes().to_vec())
        },
        81 if b.len()==8=>result(p::retail_release_images(id,u64_at(b,0)),vec![]),
        82 if b.len()==8=>{
            let mut out=[0;3];let code=p::retail_typed_masks(id,u64_at(b,0),&mut out);
            result(code,out.into_iter().flat_map(u32::to_le_bytes).collect())
        },
        83 if (40..=1032).contains(&b.len())&&(b.len()-8)%32==0=>{
            let table:Vec<_>=b[8..].chunks_exact(32).map(|v|std::array::from_fn(|i|u32_at(v,i*4))).collect();
            let mut out=0;let code=p::retail_capture_typed(id,u64_at(b,0),&table,&mut out);
            result(code,out.to_le_bytes().to_vec())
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
            scratch.resize(n,0);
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
        let rts=words(&[1,1,24,0,0,0,0,0,36,2,44,0,1,3,1,2,1,1,5,1,0]);
        let mut root=b"DXBC".to_vec();root.resize(20,0);
        root.extend(words(&[1,44+rts.len() as u32,1,36]));root.extend(b"RTS0");
        root.extend(words(&[rts.len() as u32]));root.extend(rts);
        if std::env::var_os("WH_TEST_IMAGE_CHILD").is_none(){
            // Run with process-local package paths even under parallel cargo test.
            let dir=std::env::temp_dir().join(format!("wh-public-image-table-{}",std::process::id()));
            fs::create_dir(&dir).unwrap();
            let mut compiler=Command::new("glslc").args(["-fshader-stage=compute","-o","-","-"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            compiler.stdin.take().unwrap().write_all(br#"#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(local_size_x=1) in;
layout(set=1,binding=3) uniform texture2D src;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
void main(){ivec2 x=ivec2(gl_GlobalInvocationID.xy);imageStore(dst,x,texelFetch(src,x,0)*2.0+1.0);}
"#).unwrap();
            let compiled=compiler.wait_with_output().unwrap();assert!(compiled.status.success());
            let spv=compiled.stdout;
            let mut pkg=b"WHCSO1\0\0".to_vec();
            pkg.extend(words(&[1,root.len() as u32,fixture.len() as u32,spv.len() as u32,2]));
            pkg.extend(&root);pkg.extend(fixture);pkg.extend(&spv);pkg.extend(words(&[1,3,0,1,1029,1]));
            let hash=|bytes:&[u8]|Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect::<String>();
            let meta=serde_json::json!([{"index":0,"root_sha256":hash(&root),"shader_sha256":hash(fixture),
                "normalized_spirv_sha256":hash(&spv),"physical_resources":[
                {"set":1,"register":3,"kind":0,"normalized_binding":3,"byte_offset":64},
                {"set":1,"register":5,"kind":1,"normalized_binding":1029,"byte_offset":0}],"bindings":[
                {"set":1,"binding":3,"kind":"sampled_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Unknown"},
                {"set":1,"binding":1029,"kind":"storage_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Rgba32f"}]}]);
            fs::write(dir.join("public.pkg"),&pkg).unwrap();
            fs::write(dir.join("public.json"),meta.to_string()).unwrap();
            let child=Command::new(std::env::current_exe().unwrap())
                .args(["--exact","transport_tests::immutable_image_tables_wire_vulkan","--ignored","--nocapture"])
                .env("WH_TEST_IMAGE_CHILD","1").env("WORMHOLE_NATIVE_RETAIL_COMPUTE",dir.join("public.pkg"))
                .env("WORMHOLE_NATIVE_RETAIL_BINDINGS",dir.join("public.json")).status().unwrap();
            fs::remove_dir_all(&dir).unwrap();assert!(child.success());return;
        }
        let mut session=Session{id:None};let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        call(1,&words(&[0])).unwrap();
        let mut request=words(&[root.len() as u32,fixture.len() as u32]);request.extend(root);request.extend(fixture);
        let pipeline=call(71,&request).unwrap();assert_eq!(call(79,&pipeline).unwrap(),words(&[4,1]));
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
    }
    #[test]
    #[ignore="requires Vulkan 1.3, the validation layer and glslc"]
    fn mixed_uniform_tables_wire_vulkan(){
        use std::{fs,process::{Command,Stdio}};
        use sha2::{Digest,Sha256};
        let words=|v:&[u32]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let wide=|v:&[u64]|v.iter().flat_map(|x|x.to_le_bytes()).collect::<Vec<_>>();
        let fixture=b"public synthetic mixed uniform image table";
        let rts=words(&[1,1,24,1,104,0,0,0,36,3,44,0,1,3,1,2,1,1,5,1,0,2,1,7,1,1, 0,3,3,3,0,1,8,2,0,0,0,1,0]);
        let mut root=b"DXBC".to_vec();root.resize(20,0);
        root.extend(words(&[1,44+rts.len() as u32,1,36]));root.extend(b"RTS0");
        root.extend(words(&[rts.len() as u32]));root.extend(rts);
        if std::env::var_os("WH_TEST_UNIFORM_CHILD").is_none(){
            // Run with process-local package paths even under parallel cargo test.
            let dir=std::env::temp_dir().join(format!("wh-public-uniform-table-{}",std::process::id()));
            fs::create_dir(&dir).unwrap();
            let mut compiler=Command::new("glslc").args(["-fshader-stage=compute","-o","-","-"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            compiler.stdin.take().unwrap().write_all(br#"#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(local_size_x=1) in;
layout(set=1,binding=3) uniform texture2D src;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
layout(set=1,binding=2055,std140) uniform Params { vec4 mul; vec4 add; } params;
layout(set=1,binding=3072) uniform sampler sample_state;
void main(){ivec2 x=ivec2(gl_GlobalInvocationID.xy);vec2 uv=(vec2(x)+vec2(0.5))/vec2(8,2);imageStore(dst,x,textureLod(sampler2D(src,sample_state),uv,0.0)*params.mul+params.add);}
"#).unwrap();
            let compiled=compiler.wait_with_output().unwrap();assert!(compiled.status.success());
            let spv=compiled.stdout;
            let mut pkg=b"WHCSO1\0\0".to_vec();
            pkg.extend(words(&[1,root.len() as u32,fixture.len() as u32,spv.len() as u32,4]));
            pkg.extend(&root);pkg.extend(fixture);pkg.extend(&spv);pkg.extend(words(&[1,3,0,1,1029,1,1,2055,2,1,3072,3]));
            let hash=|bytes:&[u8]|Sha256::digest(bytes).iter().map(|b|format!("{b:02x}")).collect::<String>();
            let meta=serde_json::json!([{"index":0,"root_sha256":hash(&root),"shader_sha256":hash(fixture),
                "normalized_spirv_sha256":hash(&spv),"physical_resources":[
                {"set":1,"register":3,"kind":0,"normalized_binding":3,"byte_offset":64},
                {"set":1,"register":5,"kind":1,"normalized_binding":1029,"byte_offset":0},
                {"set":1,"register":7,"kind":2,"normalized_binding":2055,"byte_offset":96}],"bindings":[
                {"set":1,"binding":3,"kind":"sampled_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Unknown"},
                {"set":1,"binding":1029,"kind":"storage_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Rgba32f"},
                {"set":1,"binding":2055,"kind":"uniform_buffer","count":1},
                {"set":1,"binding":3072,"kind":"sampler","count":1}]}]);
            fs::write(dir.join("public.pkg"),&pkg).unwrap();
            fs::write(dir.join("public.json"),meta.to_string()).unwrap();
            let child=Command::new(std::env::current_exe().unwrap())
                .args(["--exact","transport_tests::mixed_uniform_tables_wire_vulkan","--ignored","--nocapture"])
                .env("WH_TEST_UNIFORM_CHILD","1").env("WORMHOLE_NATIVE_RETAIL_COMPUTE",dir.join("public.pkg"))
                .env("WORMHOLE_NATIVE_RETAIL_BINDINGS",dir.join("public.json")).status().unwrap();
            fs::remove_dir_all(&dir).unwrap();assert!(child.success());return;
        }
        let mut session=Session{id:None};let arena=File::open("/dev/null").unwrap();let mut scratch=Vec::new();
        let mut call=|op,b:&[u8]|dispatch(&mut session,b"/",&arena,op,b,&mut scratch);
        call(1,&words(&[0])).unwrap();
        let mut request=words(&[root.len() as u32,fixture.len() as u32]);request.extend(root);request.extend(fixture);
        let pipeline=call(71,&request).unwrap();assert!(call(79,&pipeline).is_err());assert_eq!(call(82,&pipeline).unwrap(),words(&[4,1,8]));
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
        let uniforms=u64_at(&call(10,&wide(&[1024])).unwrap(),0);
        let cbv=|id,offset,bytes|{let mut b=wide(&[id,offset,bytes]);b.extend(words(&[0x57484342,0]));b};
        let mut data=wide(&[uniforms,0]);data.extend([2.0f32;4].into_iter().chain([1.0;4]).flat_map(f32::to_le_bytes));
        call(11,&data).unwrap();
        let mut data=wide(&[uniforms,256]);data.extend([3.0f32;4].into_iter().chain([7.0;4]).flat_map(f32::to_le_bytes));
        call(11,&data).unwrap();
        let heap=u64_at(&call(25,&wide(&[131072])).unwrap(),0);
        let placed=u64_at(&call(27,&wide(&[heap,65536,1024])).unwrap(),0);
        call(16,&wide(&[uniforms,256,placed,256,32])).unwrap();
        // Closing the public heap handle retains its placed allocation.
        call(26,&wide(&[heap])).unwrap();
        let mut table=pipeline.clone();table.extend(&keys[1]);table.extend([0;32]);table.extend(&keys[0]);table.extend(cbv(uniforms,0,32));
        assert!(call(80,&table).is_err());
        let first=u64_at(&call(83,&table).unwrap(),0);
        table[8..40].copy_from_slice(&keys[3]);table[72..104].copy_from_slice(&keys[2]);
        table[104..136].copy_from_slice(&cbv(placed,256,32));
        let second=u64_at(&call(83,&table).unwrap(),0);
        for bad in [cbv(uniforms,1,32),cbv(uniforms,0,0),cbv(uniforms,1024,32),cbv(u64::MAX,0,32),cbv(uniforms,0,65552)]{
            table[104..136].copy_from_slice(&bad);assert!(call(83,&table).is_err());
        }
        assert!(call(83,&table[..104]).is_err());assert!(call(37,&pipeline).is_err());
        table[104..136].copy_from_slice(&cbv(placed,256,32));
        table[128..132].fill(0);assert!(call(83,&table).is_err());
        assert!(call(15,&wide(&[uniforms])).is_err());
        assert!(call(28,&wide(&[placed])).is_err());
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
            let (mul,add)=if src==0{(2.0,1.0)}else{(3.0,7.0)};
            let expected:Vec<_>=values[64*src..64*(src+1)].iter().flat_map(|v|(v*mul+add).to_le_bytes()).collect();
            assert_eq!(call(12,&read).unwrap(),expected);
        }
        for snapshot in [first,second]{
            call(81,&wide(&[snapshot])).unwrap();assert!(call(40,&dispatch_row(snapshot,8)).is_err());
        }
        call(15,&wide(&[uniforms])).unwrap();
        call(28,&wide(&[placed])).unwrap();
        table[104..136].copy_from_slice(&cbv(placed,256,32));assert!(call(83,&table).is_err());
        table[104..136].copy_from_slice(&cbv(uniforms,0,32));assert!(call(83,&table).is_err());
        for id in images{call(22,&wide(&[id])).unwrap();}
        call(37,&pipeline).unwrap();call(15,&wide(&[buffer])).unwrap();call(2,&[]).unwrap();
        println!("V07 MIXED_UNIFORM_WIRE PASS bytes=512 snapshots=2 backing=direct,placed");
    }
    #[test]fn scratch_retention_bound(){
        let mut buffer=vec![7;4096];let cap=buffer.capacity();
        trim_scratch(&mut buffer);assert_eq!(buffer.capacity(),cap);
        buffer.resize(SCRATCH_RETAIN+1,9);
        trim_scratch(&mut buffer);assert_eq!(buffer.capacity(),0);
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
        body.resize(n,0);stream.read_exact(&mut body)?;
        let r=dispatch(&mut session,dir,arena,op,&body,&mut scratch);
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
    if args.len()!=2{return Err("usage: native-host READY_FILE ABSOLUTE_SHADER_DIR".into());}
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
