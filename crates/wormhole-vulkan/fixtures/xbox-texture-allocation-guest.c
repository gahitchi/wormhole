/* SPDX-License-Identifier: GPL-3.0-only */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"texture allocation failed line %d: %s\n",__LINE__,#x);return 1;}}while(0)
int main(void){
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    Device *d=NULL;
    CHECK(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,(void **)&d)==S_OK);
    D3D12_RESOURCE_DESC im={0};im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    im.Width=3840;im.Height=2160;im.DepthOrArraySize=im.MipLevels=1;
    im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.SampleDesc.Count=1;
    im.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    D3D12_RESOURCE_ALLOCATION_INFO a={0},b={0},pair={0};
    CHECK(allocation_info(&a,d,0,1,&im)==&a);
    CHECK(a.SizeInBytes>=UINT64_C(33177600)&&a.SizeInBytes!=UINT64_MAX&&a.Alignment>=65536);
    CHECK(!(a.Alignment&(a.Alignment-1))&&a.SizeInBytes%a.Alignment==0);
    im.Alignment=65536;
    CHECK(allocation_info(&b,d,1,1,&im)==&b&&b.SizeInBytes==a.SizeInBytes&&b.Alignment==a.Alignment);
    D3D12_RESOURCE_DESC two[]={im,im};
    CHECK(allocation_info(&pair,d,1,2,two)==&pair&&pair.SizeInBytes==2*a.SizeInBytes&&pair.Alignment==a.Alignment);
    D3D12_RESOURCE_ALLOCATION_INFO bad={0};
    im.Alignment=4096;CHECK(allocation_info(&bad,d,1,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
    im.Alignment=65536;im.MipLevels=2;CHECK(allocation_info(&bad,d,1,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
    im.MipLevels=1;
    CHECK(allocation_info(&bad,d,2,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    Resource *resource=NULL;
    if(getenv("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB")){
        CHECK(create_resource(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,(void **)&resource)==S_OK&&resource);
        CHECK(release(&resource->obj)==0);resource=NULL;
        D3D12_HEAP_DESC hd={0};hd.SizeInBytes=a.SizeInBytes;hd.Properties=heap;hd.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES;
        MemoryHeap *pool=NULL;CHECK(create_memory_heap(d,&hd,&IID_ID3D12Heap,(void **)&pool)==S_OK&&pool);
        CHECK(create_placed(d,pool,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,(void **)&resource)==S_OK&&resource);
        CHECK(release(&resource->obj)==0);CHECK(release(&pool->obj)==0);
        puts("V07 TEXTURE 4K CREATE PASS committed=1 placed=1");
    }else{
        CHECK(FAILED(create_resource(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,(void **)&resource))&&!resource);
        puts("V07 TEXTURE 4K BUDGET PASS query=1 creation_rejected=1");
    }
    printf("V07 TEXTURE 4K REQUIREMENTS PASS bytes=%llu alignment=%llu explicit=1 aggregate=1 invalid_rejected=3\n",(unsigned long long)a.SizeInBytes,(unsigned long long)a.Alignment);
    CHECK(release(&d->obj)==0);
    return 0;
}
