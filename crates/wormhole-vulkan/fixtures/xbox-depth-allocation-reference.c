/* SPDX-License-Identifier: GPL-3.0-only */
/* Adapted from xbox-texture-allocation-abi-guest.c at 52c651e0d2cc64998900ebfdcc9c0f33c60bde59.
 * Independent, metadata-only comparison of authorized local providers.
 * No title, resource creation, shader execution or feature admission. */
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"slot25 ABI failed line %d: %s\n",__LINE__,#x);return 1;}}while(0)
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *Allocation)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const D3D12_RESOURCE_DESC *);
typedef struct {
    uint64_t before[2];
    D3D12_RESOURCE_ALLOCATION_INFO value;
    uint64_t after[2];
} Guard;
_Static_assert(sizeof(D3D12_RESOURCE_ALLOCATION_INFO)==16,"allocation result ABI");
_Static_assert(sizeof(D3D12_RESOURCE_DESC)==56,"resource descriptor ABI");
static const uint64_t sentinel=UINT64_C(0xbadc0ffee0ddf00d);
static void reset(Guard *g){
    g->before[0]=g->before[1]=g->after[0]=g->after[1]=sentinel;
    g->value.SizeInBytes=0;g->value.Alignment=0;
}
static int guards(const Guard *g){
    return g->before[0]==sentinel&&g->before[1]==sentinel&&g->after[0]==sentinel&&g->after[1]==sentinel;
}
static const GUID device11={0x5405c344,0xd457,0x444e,{0xb4,0xdd,0x23,0x66,0xe4,0x5a,0xee,0x39}};
typedef HRESULT (WINAPI *ConfigureVm)(void *);
static int probe(Allocation allocate,void *d,unsigned format,unsigned flags,unsigned width,unsigned height){
    D3D12_RESOURCE_DESC tex={0};
    tex.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;tex.Width=width;tex.Height=height;
    tex.DepthOrArraySize=tex.MipLevels=1;tex.Format=(DXGI_FORMAT)format;tex.SampleDesc.Count=1;
    tex.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;tex.Flags=(D3D12_RESOURCE_FLAGS)flags;
    D3D12_RESOURCE_DESC saved=tex;Guard g;reset(&g);
    printf("V07 SLOT25_REFERENCE_BEGIN format=%u flags=%08x width=%u height=%u\n",format,flags,width,height);
    D3D12_RESOURCE_ALLOCATION_INFO *result=allocate(&g.value,d,1,1,&tex);
    CHECK(result==&g.value&&guards(&g)&&!memcmp(&tex,&saved,sizeof(tex)));
    uint64_t bytes=g.value.SizeInBytes,a=g.value.Alignment;
    const char *classification="invalid_result";
    if(bytes==UINT64_MAX)classification="rejected";
    else if(bytes&&a&&!(a&(a-1))&&bytes%a==0)classification="extent";
    printf("V07 SLOT25_REFERENCE_ROW format=%u flags=%08x width=%u height=%u bytes=%llu alignment=%llu result=%s\n",
        format,flags,width,height,(unsigned long long)bytes,(unsigned long long)a,classification);
    CHECK(strcmp(classification,"invalid_result")!=0);
    return 0;
}
int main(int argc,char **argv){
    setvbuf(stdout,NULL,_IONBF,0);
    SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOGPFAULTERRORBOX);
    CHECK(argc==2&&(!strcmp(argv[1],"base")||!strcmp(argv[1],"retail")));
    const int retail=!strcmp(argv[1],"retail");
    /* Load only the explicitly staged app-local DLL, not a global override. */
    WCHAR path[32768];DWORD n=GetModuleFileNameW(NULL,path,(DWORD)(sizeof(path)/sizeof(*path)));
    CHECK(n>0&&n<sizeof(path)/sizeof(*path));
    WCHAR *leaf=wcsrchr(path,L'\\');CHECK(leaf);
    CHECK((size_t)(leaf-path)+1+sizeof(L"d3d12_xs.dll")/sizeof(WCHAR)<=sizeof(path)/sizeof(*path));
    wcscpy(leaf+1,L"d3d12_xs.dll");
    HMODULE module=LoadLibraryExW(path,NULL,LOAD_WITH_ALTERED_SEARCH_PATH);
    if(!module)fprintf(stderr,"V07 SLOT25_REFERENCE_LOAD_ERROR win32=%lu\n",(unsigned long)GetLastError());
    CHECK(module);
    Factory factory=(Factory)(Slot)GetProcAddress(module,"D3D12XboxCreateDevice");CHECK(factory);
    void *d=NULL;HRESULT hr;
    if(retail){
        ConfigureVm configure=(ConfigureVm)(Slot)GetProcAddress(module,"D3D12ConfigureVirtualMemoryX");
        CHECK(configure);
        uint32_t vm[8]={0,1};hr=configure(vm);
        printf("V07 SLOT25_REFERENCE_VM hr=%08lx\n",(unsigned long)(uint32_t)hr);CHECK(SUCCEEDED(hr));
        uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
        hr=factory(NULL,params,&device11,&d);
    }else{
        uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
        hr=factory(NULL,params,&IID_ID3D12Device,&d);
    }
    printf("V07 SLOT25_REFERENCE_FACTORY mode=%s hr=%08lx object=%u\n",argv[1],(unsigned long)(uint32_t)hr,(unsigned)(d!=NULL));
    CHECK(SUCCEEDED(hr)&&d);
    Slot *vt=*(Slot **)d;CHECK(vt&&vt[25]&&vt[2]);
    Allocation allocate=(Allocation)vt[25];
    /* The exact observed request is near the start, after ordinary controls.
     * Each row is a metadata observation, never proof of UAV/draw behavior. */
    CHECK(!probe(allocate,d,28,1,2560,1440));
    CHECK(!probe(allocate,d,19,2,2560,1440));
    CHECK(!probe(allocate,d,19,UINT32_C(0x80300006),2560,1440));
    const unsigned formats[]={19,39,44,53};
    const unsigned flags[]={2,6,0x00300002,0x00300006,0x80000002,0x80000006,0x80300002,0x80300006};
    for(unsigned i=0;i<sizeof(formats)/sizeof(formats[0]);i++){
        for(unsigned j=0;j<sizeof(flags)/sizeof(flags[0]);j++){
            CHECK(!probe(allocate,d,formats[i],flags[j],17,9));
        }
    }
    ULONG refs=((Release)vt[2])(d);
    printf("V07 SLOT25_REFERENCE_COMPLETE mode=%s rows=35 remaining_refs=%lu\n",argv[1],(unsigned long)refs);
    CHECK(FreeLibrary(module));
    return 0;
}
