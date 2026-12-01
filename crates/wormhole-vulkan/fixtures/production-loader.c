/* SPDX-License-Identifier: GPL-3.0-only */
/* Direct imports under the production DLL name. Synthetic, no title data. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include <stdlib.h>
typedef void (WINAPI *Slot)(void);
typedef ULONG (WINAPI *Release)(void *);
typedef struct {uint32_t flags,entries,preserve,pad;uint64_t start,end;} VmRecord;
__declspec(dllimport) HRESULT WINAPI D3D12ConfigureVirtualMemoryX(VmRecord *);
__declspec(dllimport) HRESULT WINAPI D3D12XboxCreateDevice(void *,const void *,const GUID *,void **);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"MVP PRODUCTION LOADER failed line=%d\n",__LINE__);return 1;}}while(0)
int main(int argc,char **argv){
    if(argc==2&&!strcmp(argv[1],"--reject-capacity")){
        uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
        void *dev=(void *)1;
        CHECK(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,&dev)==E_NOTIMPL&&!dev);
        puts("MVP CAPACITY GUEST REJECT PASS");
        return 0;
    }
    HMODULE m=GetModuleHandleW(L"d3d12_xs.dll");
    CHECK(m);
    wchar_t expected[4096],actual[4096];
    DWORD a=GetFullPathNameW(L"d3d12_xs.dll",4096,expected,NULL);
    DWORD b=GetModuleFileNameW(m,actual,4096);
    CHECK(a&&a<4096&&b&&b<4096&&!_wcsicmp(expected,actual));
    CHECK(!GetModuleHandleW(L"d3d12_xs_native.dll"));
    /* Local accepted XMem probe only: verify module path and named export
       resolution, without inventing allocation signatures or invoking them. */
    HMODULE memory=NULL;
    const char *probe=getenv("WORMHOLE_NATIVE_PROBE_XMEM");
    if(probe&&!strcmp(probe,"1")){
        memory=LoadLibraryW(L"xmem.dll");CHECK(memory);
        a=GetFullPathNameW(L"xmem.dll",4096,expected,NULL);
        b=GetModuleFileNameW(memory,actual,4096);
        CHECK(a&&a<4096&&b&&b<4096&&!_wcsicmp(expected,actual));
        const char *required[]={"XMemAlloc","XMemAllocDefault","XMemAllocatePhysicalPages",
            "XMemFree","XMemFreeDefault","XMemFreePhysicalPages","XMemGetWorkingSetStatistics",
            "XMemIsToolsMemAvailable","XMemMapPhysicalPages","XMemMapPhysicalPagesScatter",
            "XMemTransferMemory","XMemVirtualAlloc"};
        for(unsigned i=0;i<sizeof(required)/sizeof(required[0]);i++)CHECK(GetProcAddress(memory,required[i]));
        puts("MVP ACTUAL XMEM LOADER PASS named_exports=12");
    }
    const char *names[]={"D3D12ConfigureVirtualMemoryX","D3D12SerializeVersionedRootSignature","D3D12XboxCreateDevice"};
    const WORD ord[]={5,11,13};
    for(unsigned i=0;i<3;i++){
        FARPROC p=GetProcAddress(m,names[i]);
        CHECK(p&&p==GetProcAddress(m,MAKEINTRESOURCEA(ord[i])));
    }
    VmRecord r={0,1,0,0,0,0};
    CHECK(D3D12ConfigureVirtualMemoryX(&r)==(HRESULT)0x10000000);
    CHECK(r.start==UINT64_C(0x80000000)&&r.end==UINT64_C(0x7f8000000));
    D3D12_ROOT_PARAMETER param={0};
    param.ParameterType=D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS;
    param.Constants=(D3D12_ROOT_CONSTANTS){0,0,4};
    param.ShaderVisibility=D3D12_SHADER_VISIBILITY_ALL;
    D3D12_VERSIONED_ROOT_SIGNATURE_DESC d={0};
    d.Version=D3D_ROOT_SIGNATURE_VERSION_1_0;
    d.Desc_1_0=(D3D12_ROOT_SIGNATURE_DESC){1,&param,0,NULL,D3D12_ROOT_SIGNATURE_FLAG_NONE};
    ID3DBlob *blob=NULL,*error=NULL;
    CHECK(SUCCEEDED(D3D12SerializeVersionedRootSignature(&d,&blob,&error))&&blob&&!error);
    CHECK(blob->lpVtbl->GetBufferSize(blob)>=44&&!memcmp(blob->lpVtbl->GetBufferPointer(blob),"DXBC",4));
    CHECK(blob->lpVtbl->Release(blob)==0);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *dev=NULL;
    CHECK(SUCCEEDED(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,&dev))&&dev);
    r.entries=33;
    CHECK(D3D12ConfigureVirtualMemoryX(&r)==E_FAIL&&r.end==UINT64_C(0x7f8000000));
    CHECK(((Release)(*(Slot **)dev)[2])(dev)==0);
    if(memory)FreeLibrary(memory);
    puts("MVP PRODUCTION LOADER PASS direct_imports=3 ordinals=3 native_device=1");
    return 0;
}
