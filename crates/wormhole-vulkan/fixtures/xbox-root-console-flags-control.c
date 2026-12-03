#include "xbox-native-provider.c"
#define REQUIRE(x) do { if(!(x)){fprintf(stderr,"CONSOLE ROOT CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;} } while(0)
int main(void){
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *obj=NULL;
    REQUIRE(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,&obj)==S_OK);
    Device *d=obj;
    /* Synthetic RTS0 1.1 with the observed flags, not the title's blob. */
    uint32_t blob[]={0x43425844,0,0,0,0,1,140,1,36,0x30535452,96,
        2,3,24,0,0,0x03000000,
        1,0,60,1,0,72,1,0,84,
        0,0,1,1,0,2,2,0,3};
    REQUIRE(sizeof(blob)==140);
    void *out=NULL;
    REQUIRE(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1)==S_OK&&out);
    Root *r=out;
    REQUIRE(r->metadata_only&&!r->inline_abi&&r->len==sizeof(blob));
    REQUIRE(!memcmp(r->bytes,blob,sizeof(blob)));
    int old_compute=d->compute_enabled;d->compute_enabled=1;
    D3D12_COMPUTE_PIPELINE_STATE_DESC cp={0};
    cp.pRootSignature=(ID3D12RootSignature *)r;
    cp.CS.pShaderBytecode=blob;cp.CS.BytecodeLength=sizeof(blob);
    void *pipeline=(void *)1;
    REQUIRE(create_compute_pipeline(d,&cp,0,NULL,&IID_ID3D12PipelineState,&pipeline)==E_INVALIDARG&&!pipeline);
    d->compute_enabled=old_compute;
    REQUIRE(release(&r->obj)==0);
    const uint32_t invalid_flags[]={0x01000000,0x02000000,0x04000000,0x03000080};
    for(unsigned i=0;i<sizeof(invalid_flags)/sizeof(invalid_flags[0]);i++){
        blob[16]=invalid_flags[i];out=(void *)1;
        REQUIRE(FAILED(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1))&&!out);
    }
    blob[16]=0x03000000;blob[11]=1;out=(void *)1;
    REQUIRE(FAILED(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1))&&!out);
    blob[11]=2;blob[28]=65;out=(void *)1;
    REQUIRE(FAILED(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1))&&!out);
    REQUIRE(release(&d->obj)==0);
    puts("V07 CONSOLE ROOT PASS retained=1 invalid=6 pipeline_rejected=1 execution_eligible=0");
    return 0;
}
