/* SPDX-License-Identifier: GPL-3.0-only */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"PAGE POOL CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
int main(void){
    HMODULE mock=LoadLibraryW(L"xmem.dll");CHECK(mock);
    typedef LONG (WINAPI *Count)(void);
    Count calls=(Count)(Slot)GetProcAddress(mock,"WhMockSubscriptionCount");CHECK(calls&&calls()==0);
    Device d={0};const UINT n=WH_MAX_RUNS+1;
    uint64_t bytes=(uint64_t)n*WH_PAGE;
    void *p=VirtualAlloc(NULL,(SIZE_T)bytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(p);
    uint64_t base=(uint64_t)(uintptr_t)p;SIZE_T a=0,b=0,c=0;
    CHECK(register_pages(&d,base,n,&a)==E_INVALIDARG&&a==0&&calls()==0);
    CHECK(base>1);
    AcquireSRWLockExclusive(&vm_lock);vm_limit=base;ReleaseSRWLockExclusive(&vm_lock);
    CHECK(!vm_range_fits(base,bytes));
    CHECK(retail_register_pages(&d,base,n,&a)==S_OK&&a&&calls()==1);
    CHECK(register_pages(&d,base,1,&b)==E_INVALIDARG&&b==0);
    AcquireSRWLockExclusive(&vm_lock);vm_limit=0;ReleaseSRWLockExclusive(&vm_lock);
    CHECK(d.pools[0].base==base&&d.pools[0].bytes==bytes&&d.pools[0].token==a&&pool_live(&d,a));
    CHECK(retail_register_pages(&d,base,1,&b)==E_INVALIDARG&&b==0);
    CHECK(retail_register_pages(&d,base+1,1,&b)==E_INVALIDARG&&b==0);
    CHECK(retail_register_pages(&d,base,0,&b)==E_INVALIDARG&&b==0);
    CHECK(retail_register_pages(&d,base,n,NULL)==E_POINTER);
    CHECK(retail_register_pages(&d,UINT64_MAX-(WH_PAGE-1),2,&b)==E_INVALIDARG&&b==0);
    unregister_pages(&d,a);CHECK(!pool_live(&d,a));
    DWORD old;CHECK(VirtualProtect(p,(SIZE_T)WH_PAGE,PAGE_READONLY,&old));
    CHECK(retail_register_pages(&d,base,n,&b)==E_INVALIDARG&&b==0);
    CHECK(VirtualProtect(p,(SIZE_T)WH_PAGE,PAGE_READWRITE,&old));
    CHECK(VirtualFree((void *)(uintptr_t)(base+WH_PAGE),(SIZE_T)WH_PAGE,MEM_DECOMMIT));
    CHECK(retail_register_pages(&d,base,n,&b)==E_INVALIDARG&&b==0);
    CHECK(VirtualAlloc((void *)(uintptr_t)(base+WH_PAGE),(SIZE_T)WH_PAGE,MEM_COMMIT,PAGE_READWRITE));
    CHECK(retail_register_pages(&d,base,n,&b)==S_OK&&b>a&&calls()==1);
    unregister_pages(&d,b);CHECK(!pool_live(&d,b));
    CHECK(retail_register_pages(&d,base,1,&c)==S_OK&&c>b&&calls()==1);
    unregister_pages(&d,c);CHECK(VirtualFree(p,0,MEM_RELEASE));
    CHECK(retail_register_pages(&d,base,1,&a)==E_INVALIDARG&&a==0);
    CHECK(d.xmem);unsubscribe_backing(&d);FreeLibrary(d.xmem);CHECK(calls()==2);FreeLibrary(mock);
    printf("V07 PAGE DOMAIN PASS cpu_outside_gpu_window=1 legacy_gpu_limit_retained=1 large_pages=%u metadata_only=1 invalid=8 monotonic_tokens=1 subscription=1 slice_execution_qualified=0\n",n);return 0;
}
