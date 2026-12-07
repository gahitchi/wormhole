/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/native-feature-query.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    struct wh_feature_request r;
    uint32_t words[6]={28,0xdeadbeef,0xdeadbeef,0xdeadbeef,0xdeadbeef,0xdeadbeef};
    assert(wh_feature_prepare(3,words,11,&r)==WH_FEATURE_INVALID);
    assert(wh_feature_prepare(3,words,sizeof(words),&r)==WH_FEATURE_HOST);
    assert(r.format==28&&r.samples==1&&r.output_offset==4&&r.output_bytes==8&&words[1]==0xdeadbeef);
    words[0]=192;assert(wh_feature_prepare(3,words,sizeof(words),&r)==WH_FEATURE_INVALID);
    words[0]=28;words[1]=4;words[2]=0;
    assert(wh_feature_prepare(4,words,sizeof(words),&r)==WH_FEATURE_HOST);
    assert(r.samples==4&&r.output_offset==12&&r.output_bytes==4);
    words[2]=1;assert(wh_feature_prepare(4,words,sizeof(words),&r)==WH_FEATURE_LOCAL&&words[3]==0);
    words[2]=2;assert(wh_feature_prepare(4,words,sizeof(words),&r)==WH_FEATURE_INVALID);
    words[0]=45;words[1]=0xdeadbeef;
    assert(wh_feature_prepare(5,words,sizeof(words),&r)==WH_FEATURE_LOCAL&&words[1]==0xdeadbe02);
    words[0]=98;assert(wh_feature_prepare(5,words,sizeof(words),&r)==WH_FEATURE_LOCAL&&words[1]==0xdeadbe01);
    words[0]=103;assert(wh_feature_prepare(5,words,sizeof(words),&r)==WH_FEATURE_INVALID);
    words[0]=2;assert(wh_feature_prepare(12,words,sizeof(words),&r)==WH_FEATURE_LOCAL&&words[0]==1);
    words[0]=0;assert(wh_feature_prepare(12,words,sizeof(words),&r)==WH_FEATURE_INVALID);
    words[3]=0xdeadbeef;assert(wh_feature_prepare(27,words,sizeof(words),&r)==WH_FEATURE_LOCAL);
    assert(!words[0]&&!words[1]&&!words[2]&&words[3]==0xdeadbeef);
    words[2]=0xdeadbeef;assert(wh_feature_prepare(32,words,sizeof(words),&r)==WH_FEATURE_LOCAL&&words[2]==0xdeadbeef);
    assert(wh_feature_prepare(0,words,sizeof(words),&r)==WH_FEATURE_UNSUPPORTED);
    assert(wh_feature_prepare(6,words,sizeof(words),&r)==WH_FEATURE_UNSUPPORTED);
    assert(wh_feature_prepare(3,NULL,12,&r)==WH_FEATURE_INVALID);
    puts("V07 FEATURE_QUERY PASS record_sizes=1 local=1 host=1 unsupported=1 padding=1");
}
