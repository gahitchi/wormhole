// SPDX-License-Identifier: GPL-3.0-only
// Independent loader check. No title inputs or synthetic replacement DLL.
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#define CHECK(x) do { if(!(x)){fprintf(stderr,"V07 LOADER FAIL line=%d %s\n",__LINE__,#x);return 1;} } while(0)
typedef HRESULT (WINAPI *set_flags_fn)(uint32_t);
typedef uint32_t (WINAPI *get_flags_fn)(void);
typedef HRESULT (WINAPI *configure_fn)(void *);
typedef HRESULT (WINAPI *bvh_fn)(void *,UINT,uint64_t,UINT,UINT,uint64_t *);
int main(void){
    static const char *names[]={"GetFrameBufferPreserveMemorySizeBytes","D3D12ConfigureVirtualMemoryX",
        "D3D12SerializeVersionedRootSignature","D3D12XboxCreateDevice","D3D12XboxGetProcessDebugFlags",
        "D3D12XboxSetProcessDebugFlags","WhNativeBvhPrebuild"};
    static const WORD ords[]={2,5,11,13,15,16,4096};
    WCHAR path[MAX_PATH],actual[MAX_PATH];
    DWORD n=GetModuleFileNameW(NULL,path,MAX_PATH);CHECK(n&&n<MAX_PATH);
    WCHAR *end=wcsrchr(path,L'\\');CHECK(end&&end-path<MAX_PATH-14);
    wcscpy(end+1,L"d3d12_xs.dll");
    HMODULE module=LoadLibraryW(path);CHECK(module);
    n=GetModuleFileNameW(module,actual,MAX_PATH);CHECK(n&&n<MAX_PATH&&!lstrcmpiW(path,actual));
    FARPROC f[7];
    for(unsigned i=0;i<7;i++){
        f[i]=GetProcAddress(module,names[i]);
        CHECK(f[i]&&f[i]==GetProcAddress(module,MAKEINTRESOURCEA(ords[i])));
    }
    // Exercise independently safe entry points and the rejected null cases.
    set_flags_fn set=(set_flags_fn)f[5];get_flags_fn get=(get_flags_fn)f[4];
    CHECK(SUCCEEDED(set(UINT32_MAX))&&get()==0x83f00001u);
    CHECK(SUCCEEDED(set(0))&&get()==0);
    CHECK(((configure_fn)f[1])(NULL)==E_INVALIDARG);
    CHECK(((bvh_fn)f[6])(NULL,1,16,0,0,NULL)==E_POINTER);
    uint64_t sizes[2]={1,1};
    CHECK(((bvh_fn)f[6])(NULL,1,16,0,0,sizes)==E_INVALIDARG&&!sizes[0]&&!sizes[1]);
    CHECK(FreeLibrary(module));
    puts("V07 PRODUCTION_DLL_LOADER PASS exports=7 exact_path=1");
    return 0;
}
