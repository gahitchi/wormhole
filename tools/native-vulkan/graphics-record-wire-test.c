/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/graphics-record-wire.h"
#include "../../guest/graphics-pair-pool.h"
#include <assert.h>
#include <stdio.h>
typedef struct{unsigned refs,retains,releases;int fail;} Control;
static void *retain(void *ctx,uint64_t address,uint64_t bytes,WhGraphicsGuestBuffer *b){
    Control *c=ctx;if(c->fail||address<0x1000||address>0x1100||bytes>0x1100-address)return NULL;
    c->refs++;c->retains++;*b=(WhGraphicsGuestBuffer){0x1000,9,0,256};return c;
}
static void drop(void *ctx,void *owner){Control *c=ctx;assert(owner==c&&c->refs);c->refs--;c->releases++;}
static void test_ranges(void){
    WhGraphicsRecordPlan p={.parameter=2,.count=3,.descriptor={3,4,9},.flags={0,0x100,0x101}};
    uint32_t format=0xfacu|(77u<<12)|(1u<<24)|(1u<<28);
    WhGraphicsRecord r[3]={{2,3,{0}},{2,4,{0x1000,16u<<16,4,format}},{2,9,{0x1040,16u<<16,4,format}}};
    Control c={0};WhGraphicsRecordRanges out={0};
    assert(wh_graphics_record_ranges(&p,r,&c,retain,drop,&out));
    assert(out.count==1&&c.refs==1&&c.retains==2&&c.releases==1);
    wh_graphics_record_ranges_release(&out,&c,drop);assert(!out.count&&!c.refs);
    r[2].words[0]=0x1100;assert(!wh_graphics_record_ranges(&p,r,&c,retain,drop,&out));assert(!out.count&&!c.refs);
    r[2].words[0]=0x1040;r[2].words[3]=0;assert(!wh_graphics_record_ranges(&p,r,&c,retain,drop,&out));assert(!out.count&&!c.refs);
    r[2].words[3]=format;c.fail=1;assert(!wh_graphics_record_ranges(&p,r,&c,retain,drop,&out));assert(!out.count&&!c.refs);
    assert(c.retains==c.releases);
    puts("V07 GUEST_GRAPHICS_RECORD_RANGES PASS dedup=1 rollback=1 malformed=1 missing=1");
}
int main(void){
    test_ranges();
    const uint32_t formats[]={20,40,45,55};
    for(unsigned i=0;i<4;i++)for(unsigned elements=1;elements<=32;elements++){
        uint32_t f=formats[i];
        assert(wh_graphics_normalized_profile(1,1,0,f,elements,0,0));
        assert(wh_graphics_native_dsv(f,0,1)==0);
        assert(wh_graphics_native_dsv(f,1,1)==f);
        assert(wh_graphics_depth_binding(0,1,f,0,0,0));
        assert(wh_graphics_depth_binding(0,1,f,1,f,1));
        assert(!wh_graphics_depth_binding(0,1,f,1,f,0));
        assert(!wh_graphics_depth_binding(0,1,f,1,0,1));
        assert(!wh_graphics_depth_binding(1,1,f,0,0,0));
        assert(wh_graphics_depth_binding(1,1,f,1,f,1));
    }
    assert(!wh_graphics_normalized_profile(1,1,0,20,0,0,0));
    assert(wh_graphics_native_dsv(20,0,0)==20);
    assert(!wh_graphics_depth_binding(0,0,20,1,20,1));
    assert(wh_graphics_normalized_profile(1,1,0,20,0,0,1));
    assert(wh_graphics_normalized_profile(1,1,0,20,0,1,0));
    assert(!wh_graphics_normalized_profile(1,0,0,20,1,0,1));
    assert(!wh_graphics_depth_binding(0,1,0,1,20,1));
    puts("V07 GUEST INACTIVE_DEPTH_PROFILE PASS formats=4 named_counts=32 legacy_preserved=1");
    WhRawPairPool pool={0};
    uint8_t original[]={1,2,3,4,5,6},changed[]={1,2,3,4,5,7};
    const size_t budget=2*(sizeof(WhRawPair)+sizeof(original));
    WhRawPair *one=wh_raw_pair_retain(&pool,original,3,original+3,3,budget);
    assert(one&&pool.nodes==1&&one->refs==1);
    for(unsigned i=0;i<6000;i++)
        assert(wh_raw_pair_retain(&pool,original,3,original+3,3,budget)==one);
    assert(one->refs==6001&&pool.nodes==1&&pool.bytes==sizeof(*one)+6);
    WhRawPair *two=wh_raw_pair_retain(&pool,changed,3,changed+3,3,budget);
    assert(two&&two!=one&&pool.nodes==2);
    assert(!wh_raw_pair_retain(&pool,original,2,original+2,4,budget));
    assert(pool.nodes==2&&one->refs==6001);
    for(unsigned i=0;i<6001;i++)assert(wh_raw_pair_release(&pool,one));
    assert(pool.nodes==1);
    WhRawPair *split=wh_raw_pair_retain(&pool,original,2,original+2,4,budget);
    assert(split&&split!=two&&split->vs==2&&split->ps==4);
    assert(wh_raw_pair_release(&pool,two)&&wh_raw_pair_release(&pool,split));
    assert(!pool.nodes&&!pool.bytes);
    puts("V07 GUEST_RAW_PAIR_POOL PASS shared=6001 distinct=2 split=1 budget_reject=1 retired=1");
    /* Exhaust evidence budget: qualified diagnostic routes must persist
       but ordinary execution and unsupported root profiles stay separate. */
    for(unsigned i=0;i<16384;i++){
        int captured=i<128;
        assert(wh_graphics_capture_route(0,1,captured,1));
        assert(wh_graphics_capture_route(0,1,captured,0)==captured);
        assert(!wh_graphics_capture_route(1,1,captured,1));
        assert(!wh_graphics_capture_route(0,0,captured,1));
    }
    puts("V07 GUEST_RAW_OBSERVATION_ROUTE PASS requests=16384 capture_limit=128");
    for(unsigned flags=0;flags<32;flags++){
        assert(wh_graphics_split_recovery(flags&1,flags&2,flags&4,flags&8,flags&16)==(flags==31));
    }
    puts("V07 GUEST_SPLIT_ROUTE_RECOVERY PASS profiles=32 recoverable=1 rejected=31");
    WhInputDraw observation={.image=1,.count=3,.instances=1};
    uint8_t draw_wire[WH_INPUT_DRAW_MAX]={0};
    assert(wh_ia_draw_valid(&observation,1,0));
    assert(!wh_ia_draw_profile(&observation,draw_wire,sizeof(draw_wire),1));
    observation.pipeline=9;assert(!wh_ia_draw_valid(&observation,1,0));
    assert(wh_ia_draw_profile(&observation,draw_wire,sizeof(draw_wire),1)==72);
    observation.pipeline=0;observation.count=0;assert(!wh_ia_draw_valid(&observation,1,0));
    puts("V07 GUEST_RAW_OBSERVATION_WIRE PASS no_pipeline=1 no_draw_wire=1");
    uint8_t sampler_heap[64]={0},sampler_wire[48]={0};
    wh_ia_u32(sampler_heap,146);wh_ia_u32(sampler_heap+32,147);
    assert(wh_graphics_sampler_wire(sampler_heap,sizeof(sampler_heap),sampler_wire,sizeof(sampler_wire))==48);
    assert(!memcmp(sampler_wire,"WHGSS1\0\0",8)&&wh_gr_u32(sampler_wire+8)==2);
    assert(wh_gr_u32(sampler_wire+16)==146&&wh_gr_u32(sampler_wire+32)==147);
    assert(!wh_graphics_sampler_wire(sampler_heap,sizeof(sampler_heap),sampler_wire,47));
    sampler_heap[63]=1;assert(!wh_graphics_sampler_wire(sampler_heap,sizeof(sampler_heap),sampler_wire,48));
    assert(wh_gr_u32(sampler_wire+32)==147);
    puts("V07 GUEST_GRAPHICS_SAMPLER_WIRE PASS slots=2 stride=16 padding_reject=1");
    const uint8_t root[]={'r'},vs[]={'v'},ps[]={'s'};
    WhGraphicsRecord records[2]={{2,7,{11,1,2,3,4,5,6,7}},{2,8,{19,1,2,3,4,5,6,7}}};
    WhGraphicsGuestBuffer buffer={0x1000,9,16,128};
    uint8_t out[159],expected[159]={0};
    memcpy(expected,"WHGRS1\0\0",8);
    expected[8]=2;expected[12]=15;expected[16]=2;expected[20]=1;
    expected[32]=expected[36]=expected[40]=1;memcpy(expected+44,"rvs",3);
    for(unsigned i=0;i<2;i++){
        size_t at=47+40*i;expected[at]=2;expected[at+4]=(uint8_t)(7+i);
        expected[at+8]=(uint8_t)(11+8*i);
        for(unsigned j=1;j<8;j++)expected[at+8+4*j]=(uint8_t)j;
    }
    expected[128]=16;expected[135]=9;expected[143]=16;expected[151]=128;
    assert(wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out))==sizeof(out));
    assert(!memcmp(out,expected,sizeof(out)));
    assert(!wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out)-1));
    records[1].descriptor=7;
    assert(!wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out)));
    records[1].descriptor=8;buffer.bytes=0;
    assert(!wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out)));
    assert(!memcmp(out,expected,sizeof(out)));
    uint8_t request[15],plan_wire[WH_GRAPHICS_RECORD_PLAN_BYTES]={0},heap[32*12]={0};
    assert(wh_graphics_record_plan_request(root,1,vs,1,ps,1,request,sizeof(request))==15);
    assert(!memcmp(request,expected+32,15));
    assert(!wh_graphics_record_plan_request(root,1,vs,1,ps,1,request,14));
    wh_ia_u32(plan_wire,2);wh_ia_u32(plan_wire+4,2);
    wh_ia_u32(plan_wire+8,3);wh_ia_u32(plan_wire+16,9);wh_ia_u32(plan_wire+20,0x101);
    WhGraphicsRecordPlan plan;
    assert(wh_graphics_record_plan_decode(plan_wire,sizeof(plan_wire),&plan));
    assert(plan.parameter==2&&plan.count==2&&plan.descriptor[1]==9&&plan.flags[1]==0x101);
    wh_ia_u32(heap+32*5,0x12345678);wh_ia_u32(heap+32*11+28,0xabcdef01);
    WhGraphicsRecord collected[2];
    assert(wh_graphics_record_collect(&plan,heap,sizeof(heap),2,collected,2)==2);
    assert(collected[0].descriptor==3&&collected[0].words[0]==0x12345678);
    assert(collected[1].descriptor==9&&collected[1].words[7]==0xabcdef01);
    WhGraphicsRecord saved[2];memcpy(saved,collected,sizeof(saved));
    assert(!wh_graphics_record_collect(&plan,heap,sizeof(heap),3,collected,2));
    assert(!wh_graphics_record_collect(&plan,heap,sizeof(heap),2,collected,1));
    assert(!memcmp(saved,collected,sizeof(saved)));
    assert(!wh_graphics_record_plan_decode(plan_wire,sizeof(plan_wire)-1,&plan));
    wh_ia_u32(plan_wire+16,3);assert(!wh_graphics_record_plan_decode(plan_wire,sizeof(plan_wire),&plan));
    wh_ia_u32(plan_wire+16,9);wh_ia_u32(plan_wire+24,1);
    assert(!wh_graphics_record_plan_decode(plan_wire,sizeof(plan_wire),&plan));
    puts("V07 GUEST_GRAPHICS_RECORD_PLAN PASS slots=2 bounds=1 immutable_reject=1");
    puts("V07 GUEST_GRAPHICS_RECORD_WIRE PASS bytes=159 negatives=3");
    return 0;
}
