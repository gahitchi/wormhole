#include "xbox-native-provider.c"
#define REQUIRE(x) do { if(!(x)){fprintf(stderr,"ROOT CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;} } while(0)
int main(void){
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *obj=NULL;
    REQUIRE(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,&obj)==S_OK);
    Device *d=obj;
    /* Original, synthetic local-root metadata, not a title shader blob. */
    uint32_t blob[]={0x43425844,0,0,0,0,1,92,1,36,0x30535452,48,1,1,24,0,0,0x80,1,0,36,0,0,1};
    void *out=NULL;
    REQUIRE(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1)==S_OK&&out);
    Root *r=out;
    REQUIRE(r->metadata_only&&!r->inline_abi&&r->len==sizeof(blob));
    REQUIRE(!memcmp(r->bytes,blob,sizeof(blob)));
    /* Force the fixture down the normal compute PSO validation path. */
    int old_compute=d->compute_enabled;
    d->compute_enabled=1;
    D3D12_COMPUTE_PIPELINE_STATE_DESC cp={0};
    cp.pRootSignature=(ID3D12RootSignature *)r;
    cp.CS.pShaderBytecode=blob;cp.CS.BytecodeLength=sizeof(blob);
    void *pipeline=(void *)1;
    REQUIRE(create_compute_pipeline(d,&cp,0,NULL,&IID_ID3D12PipelineState,&pipeline)==E_INVALIDARG&&!pipeline);
    d->compute_enabled=old_compute;
    void *again=NULL;
    REQUIRE(query(&r->obj,&IID_ID3D12RootSignature,&again)==S_OK&&again==r);
    REQUIRE(release(again)==1);
    REQUIRE(release(&r->obj)==0);
    blob[22]=65;out=(void *)1;
    REQUIRE(FAILED(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1))&&!out);
    blob[22]=1;blob[6]=91;out=(void *)1;
    REQUIRE(FAILED(create_root_impl(d,1,blob,sizeof(blob),&IID_ID3D12RootSignature,&out,1))&&!out);
    REQUIRE(release(&d->obj)==0);
    puts("V07 ROOT METADATA PASS retained=1 query=1 released=1 invalid=2 pipeline_rejected=1 execution_eligible=0");
    return 0;
}
