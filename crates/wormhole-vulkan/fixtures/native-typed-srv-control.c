/* SPDX-License-Identifier: GPL-3.0-only */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"TYPED SRV CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
int main(void){
    BYTE *data=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(data);
    uint64_t base=(uintptr_t)data;
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=6144,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    uint32_t record[8],expected[8]={(uint32_t)base,(uint32_t)(base>>32)|0x20000,3072,0x0100b204,0,0,0,0};
    CHECK(!retail_r16_srv_record(&shape,base,0,3072,0,0,record));CHECK(!memcmp(record,expected,32));
    expected[0]=(uint32_t)(base+2);expected[1]=(uint32_t)((base+2)>>32)|0x20000;expected[2]=3071;
    CHECK(!retail_r16_srv_record(&shape,base,1,3071,0,0,record));CHECK(!memcmp(record,expected,32));
    memset(record,0xab,32);
    CHECK(retail_r16_srv_record(&shape,base,1,3072,0,0,record));
    CHECK(retail_r16_srv_record(&shape,base,UINT64_MAX,1,0,0,record));
    CHECK(retail_r16_srv_record(&shape,base,0,0,0,0,record));
    CHECK(retail_r16_srv_record(&shape,base,0,3072,2,0,record));
    CHECK(retail_r16_srv_record(&shape,base,0,3072,0,1,record));
    CHECK(retail_r16_srv_record(&shape,base+1,0,3072,0,0,record));
    CHECK(retail_r16_srv_record(&shape,0,0,3072,0,0,record));
    CHECK(retail_r16_srv_record(&shape,UINT64_C(1)<<48,0,3072,0,0,record));
    CHECK(VirtualFree(data,0,MEM_RELEASE));
    CHECK(retail_r16_srv_record(&shape,base,0,3072,0,0,record));
    for(unsigned i=0;i<8;i++)CHECK(record[i]==0xababababu);
    puts("V07 TYPED SRV PASS full_range=1 subrange=1 invalid=9 unchanged_on_failure=1 execution_qualified=0");return 0;
}
