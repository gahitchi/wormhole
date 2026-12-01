/* SPDX-License-Identifier: GPL-3.0-only */
/* Independent process-state and ordinal tests, no proprietary inputs. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Configure)(void *);
typedef uint32_t (WINAPI *GetPreserve)(void);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *Register)(void *,uint64_t,UINT,SIZE_T *);
#define AT(o,n,T) ((T)((*(Slot **)(o))[n]))
#define CHECK(x) do{if(!(x)){fprintf(stderr,"MVP VM failed line=%d\n",__LINE__);return 1;}}while(0)
typedef struct {uint32_t flags,entries,preserve,pad;uint64_t start,end;} Record;
_Static_assert(sizeof(Record)==32,"Xbox VM record");
static const uint64_t start=UINT64_C(0x80000000);
static const uint64_t normal=UINT64_C(0x27d8000000);
static const uint64_t one=UINT64_C(0x7f8000000);
static const uint64_t capped=UINT64_C(0x10000000000);
int main(int argc,char **argv){
    HMODULE m=LoadLibraryW(L"d3d12_xs_native_ordinal.dll");CHECK(m);
    FARPROC c=GetProcAddress(m,"D3D12ConfigureVirtualMemoryX");
    FARPROC g=GetProcAddress(m,"GetFrameBufferPreserveMemorySizeBytes");
    CHECK(c&&c==GetProcAddress(m,MAKEINTRESOURCEA(5)));
    CHECK(g&&g==GetProcAddress(m,MAKEINTRESOURCEA(2)));
    Configure configure=(Configure)(Slot)c;GetPreserve get=(GetPreserve)(Slot)g;
    CHECK(!get()&&configure(NULL)==E_INVALIDARG);
    Record bad={2,0,123,0xdeadbeef,11,22};
    Record original=bad;
    CHECK(configure(&bad)==E_INVALIDARG&&!memcmp(&bad,&original,sizeof(bad))&&!get());
    bad.flags=0;bad.entries=34;original=bad;
    CHECK(configure(&bad)==E_INVALIDARG&&!memcmp(&bad,&original,sizeof(bad))&&!get());
    Record preserve={1,33,456,0xdeadbeef,11,22};
    CHECK(configure(&preserve)==E_FAIL&&get()==456&&!preserve.start&&!preserve.end&&preserve.pad==0xdeadbeef);
    const char *device=getenv("WORMHOLE_VM_TEST_DEVICE");
    int implicit=device&&!strcmp(device,"implicit");
    int explicit_device=device&&!strcmp(device,"explicit");
    void *dev=NULL;
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");
    CHECK(factory&&factory==(Factory)(Slot)GetProcAddress(m,MAKEINTRESOURCEA(13)));
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    if(implicit){
        CHECK(SUCCEEDED(factory(NULL,params,&IID_ID3D12Device,&dev))&&dev);
        Record late={0,1,42,0,0,0};
        CHECK(configure(&late)==E_FAIL&&get()==42&&late.start==start&&late.end==normal);
        CHECK(AT(dev,2,Release)(dev)==0);
        puts("MVP VM DEVICE PASS mode=implicit");
        return 0;
    }
    unsigned count=argc==2?(unsigned)strtoul(argv[1],NULL,10):1;
    CHECK(count==0||count==1||count==33);
    uint64_t expected=count==0?normal:(count==1?one:capped);
    Record request={0,count,0,0xabcdef01,11,22};
    CHECK(configure(&request)==(HRESULT)0x10000000&&!get()&&request.start==start&&request.end==expected&&request.pad==0xabcdef01);
    Record repeated={1,33,789,0,11,22};
    CHECK(configure(&repeated)==E_FAIL&&get()==789&&repeated.start==start&&repeated.end==expected);
    if(explicit_device){
        CHECK(SUCCEEDED(factory(NULL,params,&IID_ID3D12Device,&dev))&&dev);
        SIZE_T token=123;
        CHECK(AT(dev,74,Register)(dev,expected,1,&token)==E_INVALIDARG&&!token);
        token=123;
        CHECK(AT(dev,74,Register)(dev,expected-65536,2,&token)==E_INVALIDARG&&!token);
        token=123;
        /* No XMem DLL in this isolated fixture. A valid range below the
           advertised lower bound must reach the provider lookup. */
        CHECK(!GetModuleHandleW(L"xmem.dll"));
        CHECK(AT(dev,74,Register)(dev,65536,1,&token)==E_NOTIMPL&&!token);
        CHECK(AT(dev,2,Release)(dev)==0);
        puts("MVP VM DEVICE PASS mode=explicit");
    }
    FreeLibrary(m);
    printf("MVP VM METADATA PASS entries=%u invalid=3 preserve=1 repeat=1\n",count);
    return 0;
}
