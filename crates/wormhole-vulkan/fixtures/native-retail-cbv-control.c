/* SPDX-License-Identifier: GPL-3.0-only */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"CBV CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
int main(void){
    BYTE *data=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(data);
    uint64_t base=(uintptr_t)data;uint32_t record[8],expected[8]={(uint32_t)base,(uint32_t)(base>>32)|0x100000,96,0x1104dfac,0,0,0,0};
    CHECK(!retail_cbv_record(base,1536,record));CHECK(!memcmp(record,expected,sizeof(record)));
    CHECK(!retail_cbv_record(base+4,17,record));CHECK(record[0]==(uint32_t)(base+4)&&record[2]==2);
    CHECK(!retail_cbv_record(base,65536,record));CHECK(record[2]==4096);
    memset(record,0xab,sizeof(record));
    CHECK(retail_cbv_record(0,16,record));CHECK(retail_cbv_record(base,0,record));CHECK(retail_cbv_record(base,65537,record));
    CHECK(retail_cbv_record(base+1,16,record));CHECK(retail_cbv_record(UINT64_C(1)<<48,16,record));
    CHECK(retail_cbv_record((UINT64_C(1)<<48)-4,16,record));
    CHECK(VirtualFree(data,0,MEM_RELEASE));CHECK(retail_cbv_record(base,16,record));
    for(unsigned i=0;i<8;i++)CHECK(record[i]==0xababababu);
    puts("V07 RETAIL CBV PASS profiles=3 invalid=7 unchanged_on_failure=1 execution_qualified=0");return 0;
}
