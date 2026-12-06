/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/structured-buffer-record.h"
#include <assert.h>
#include <stdio.h>
static uint64_t expected_base,expected_bytes;
static const char *mapped(uint64_t a,uint64_t n,uint64_t *checked){
    *checked=a;return a==expected_base&&n==expected_bytes?NULL:"unmapped";
}
int main(void){
    const uint64_t address=UINT64_C(0x2edafb0000);
    uint32_t record[8],expected[8]={(uint32_t)address,(uint32_t)(address>>32)|(4u<<16),115200,0x01016fac};
    expected_base=address;expected_bytes=460800;
    assert(!wh_structured_buffer_record(460800,address,0,115200,4,2048,1,0,record,mapped));
    assert(!memcmp(record,expected,sizeof(record)));
    const uint32_t strides[]={4,12,32,180,320,2048};
    for(unsigned i=0;i<sizeof(strides)/sizeof(strides[0]);i++){
        uint32_t stride=strides[i];expected_base=address+stride;expected_bytes=3u*stride;
        assert(!wh_structured_buffer_record(460800,address,1,3,stride,2048,1,0,record,mapped));
        assert(record[0]==(uint32_t)expected_base&&record[1]==((uint32_t)(expected_base>>32)|(stride<<16))&&record[2]==3&&record[3]==0x01016fac);
        assert(!(record[4]|record[5]|record[6]|record[7]));
    }
    memcpy(expected,record,sizeof(record));
    for(unsigned i=0;i<11;i++){
        uint64_t width=460800,base=address,first=1;
        uint32_t n=3,stride=2048,flags=0;int allowed=1;
        switch(i){
        case 0:stride=0;break;case 1:stride=6;break;case 2:stride=2052;break;
        case 3:n=0;break;case 4:first=UINT64_MAX;break;case 5:flags=1;break;
        case 6:base=(UINT64_C(1)<<48)-4;break;case 7:base++;break;case 8:base+=4;break;
        case 9:allowed=0;break;case 10:width=8191;break;
        }
        assert(wh_structured_buffer_record(width,base,first,n,stride,2048,allowed,flags,record,mapped));
        assert(!memcmp(record,expected,sizeof(record)));
    }
    const unsigned formats[]={41,42,43,54,56,57,58,59,61,62,63,64};
    const unsigned sizes[]={4,4,4,2,2,2,2,2,1,1,1,1};
    const unsigned codes[]={22,20,21,13,7,11,8,12,1,5,2,6};
    for(unsigned i=0;i<12;i++){
        unsigned n=sizes[i];expected_base=address+n;expected_bytes=3*n;
        assert(!wh_typed_buffer_record(16,address,1,3,formats[i],0,1,0,record,mapped));
        assert(record[0]==(uint32_t)expected_base&&record[1]==((uint32_t)(expected_base>>32)|(n<<16)));
        assert(record[2]==3&&record[3]==(4u|(1u<<9)|(codes[i]<<12)|(1u<<24)));
        assert(!(record[4]|record[5]|record[6]|record[7]));
    }
    expected_base=address;expected_bytes=16;
    assert(!wh_typed_buffer_record(16,address,0,4,42,0,1,0,record,mapped));
    assert(record[3]==0x01014204u);
    memcpy(expected,record,sizeof(record));
    assert(wh_typed_buffer_record(16,address,0,5,42,0,1,0,record,mapped));
    assert(wh_typed_buffer_record(16,address,0,4,42,4,1,0,record,mapped));
    assert(wh_typed_buffer_record(16,address,0,4,42,0,0,0,record,mapped));
    assert(wh_typed_buffer_record(16,address,0,4,42,0,1,1,record,mapped));
    assert(wh_typed_buffer_record(16,address,0,4,39,0,1,0,record,mapped));
    assert(!memcmp(expected,record,sizeof(record)));
    puts("V07 TYPED_BUFFER_RECORD PASS scalar_formats=12 exact_r32_uint=1 negatives=5");
    puts("V07 STRUCTURED_BUFFER_RECORD PASS exact=1 strides=6 negatives=11 transactional=1");
}
