/* SPDX-License-Identifier: GPL-3.0-only */
/* Direct native and Win32 VM lifetime control. No title input. */
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
typedef LONG (WINAPI *Vm)(ULONG,ULONGLONG,ULONG,ULONG,ULONGLONG *);
typedef LONG (WINAPI *NtFree)(HANDLE,void **,SIZE_T *,ULONG);
typedef LONG (WINAPI *NtProtect)(HANDLE,void **,SIZE_T *,ULONG,ULONG *);
typedef LONG (WINAPI *NtAlloc)(HANDLE,void **,ULONG_PTR,SIZE_T *,ULONG,ULONG);
typedef LONG (WINAPI *NtAllocEx)(HANDLE,void **,SIZE_T *,ULONG,ULONG,void *,ULONG);
typedef HRESULT (WINAPI *Enable)(void);
typedef void *(WINAPI *XAlloc)(void *,SIZE_T,DWORD,uint64_t,DWORD);
typedef HRESULT (WINAPI *Acquire)(uint64_t,uint64_t,uint64_t *);
typedef HRESULT (WINAPI *Release)(uint64_t);
typedef HRESULT (WINAPI *Publish)(uint64_t,uint64_t,uint32_t);
#define GET(m,n,t) ((t)(Slot)GetProcAddress(m,n))
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V07 WINE VM NATIVE FAIL line=%d error=%lu\n",__LINE__,(unsigned long)GetLastError());return 1;}}while(0)
#define BUSY ((LONG)0x80000011u)
#define UNKNOWN ((LONG)0xc0000225u)
int main(int argc,char **argv){
    HMODULE n=GetModuleHandleW(L"ntdll.dll"),xm=LoadLibraryW(L"xmem.dll");
    CHECK(n&&xm);
    Vm vm=GET(n,"wine_wh_vm_control_v1",Vm);
    Enable enable=GET(xm,"WormholeEnableCooperativeVirtualMemoryV1",Enable);
    XAlloc allocate=GET(xm,"XMemVirtualAlloc",XAlloc);
    Acquire acquire=GET(xm,"WormholeAcquireVirtualDwordLeaseV1",Acquire);
    Release release=GET(xm,"WormholeReleaseVirtualDwordLeaseV1",Release);
    Publish publish=GET(xm,"WormholePublishVirtualDwordV1",Publish);
    CHECK(enable&&allocate&&acquire&&release&&publish);
    if(argc==2&&!strcmp(argv[1],"--auto-stock")){
        CHECK(!vm);
        CHECK(!allocate(NULL,65536,0x20401000u,0x283,0x42404u)&&GetLastError()==ERROR_NOT_SUPPORTED);
        puts("V07 WINE VM AUTO STOCK REFUSAL PASS");
        return 0;
    }
    if(argc==2&&!strcmp(argv[1],"--invalid-opt-in")){
        CHECK(!allocate(NULL,65536,0x20401000u,0x283,0x42404u)&&GetLastError()==ERROR_INVALID_PARAMETER);
        puts("V07 WINE VM INVALID OPT IN PASS");
        return 0;
    }
    if(argc==2&&!strcmp(argv[1],"--passive")){
        void *plain=allocate(NULL,65536,0x20401000u,0x283,0x42404u);
        uint64_t id=0;
        CHECK(plain&&acquire((uintptr_t)plain,65536,&id)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND)&&!id);
        CHECK(VirtualFree(plain,0,MEM_RELEASE));
        puts("V07 WINE VM PASSIVE ALLOCATION PASS");
        return 0;
    }
    if(argc==2&&!strcmp(argv[1],"--stock")){
        CHECK(!vm&&enable()==HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED));
        void *plain=allocate(NULL,65536,0x20401000u,0x283,0x42404u);
        uint64_t id=0;
        CHECK(plain&&acquire((uintptr_t)plain,65536,&id)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND)&&!id);
        CHECK(VirtualFree(plain,0,MEM_RELEASE));
        puts("V07 WINE VM STOCK REFUSAL PASS");
        return 0;
    }
    int automatic=argc==2&&!strcmp(argv[1],"--auto");
    CHECK((argc==1||automatic)&&vm);
    NtFree nf=GET(n,"NtFreeVirtualMemory",NtFree);
    NtProtect np=GET(n,"NtProtectVirtualMemory",NtProtect);
    NtAlloc na=GET(n,"NtAllocateVirtualMemory",NtAlloc);
    NtAllocEx na2=GET(n,"NtAllocateVirtualMemoryEx",NtAllocEx);
    CHECK(nf&&np&&na&&na2);
    ULONGLONG version=0;
    CHECK(vm(0,0,0,0,&version)==0&&version==UINT64_C(0x5748564d00000001));
    if(!automatic)CHECK(enable()==S_OK&&enable()==S_OK);
    /* Unmanaged allocations cannot be adopted. */
    void *plain=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    uint64_t id=0,second=0;
    CHECK(plain&&acquire((uintptr_t)plain,65536,&id)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(VirtualFree(plain,0,MEM_RELEASE));
    void *base=allocate(NULL,65536,0x20401000u,0x283,0x42404u);
    CHECK(base&&!( (uintptr_t)base & 65535));
    MEMORY_BASIC_INFORMATION m={0};
    CHECK(VirtualQuery(base,&m,sizeof(m))==sizeof(m)&&m.BaseAddress==base&&m.AllocationBase==base&&
          m.RegionSize==65536&&m.State==MEM_COMMIT&&m.Type==MEM_PRIVATE&&m.Protect==PAGE_READWRITE);
    CHECK(((uint32_t *)base)[0]==0&&((uint32_t *)base)[16383]==0);
    CHECK(acquire((uintptr_t)base,65536,&id)==S_OK&&id);
    CHECK(acquire((uintptr_t)base,65536,&second)==S_OK&&second!=id);
    CHECK(!VirtualFree(base,0,MEM_RELEASE)&&GetLastError()==ERROR_BUSY);
    DWORD old=0xdeadbeef;
    CHECK(!VirtualProtect(base,4096,PAGE_NOACCESS,&old)&&GetLastError()==ERROR_BUSY);
    CHECK(!VirtualAlloc(base,4096,MEM_COMMIT,PAGE_READONLY)&&GetLastError()==ERROR_BUSY);
    CHECK(!VirtualAlloc(base,4096,MEM_RESET,PAGE_READWRITE)&&GetLastError()==ERROR_BUSY);
    HANDLE self=GetCurrentProcess();void *p=base;SIZE_T bytes=0;ULONG prev=0;
    CHECK(nf(self,&p,&bytes,MEM_RELEASE)==BUSY);
    p=base;bytes=65536;CHECK(nf(self,&p,&bytes,MEM_RELEASE)==BUSY);
    p=(char *)base+4096;bytes=4096;CHECK(nf(self,&p,&bytes,MEM_DECOMMIT)==BUSY);
    p=base;bytes=4096;CHECK(np(self,&p,&bytes,PAGE_READONLY,&prev)==BUSY);
    p=base;bytes=4096;CHECK(na(self,&p,0,&bytes,MEM_RESET,PAGE_READWRITE)==BUSY);
    p=base;bytes=4096;CHECK(na2(self,&p,&bytes,MEM_COMMIT,PAGE_READONLY,NULL,0)==BUSY);
    HANDLE real=OpenProcess(PROCESS_VM_OPERATION,FALSE,GetCurrentProcessId());CHECK(real);
    p=base;bytes=0;CHECK(nf(real,&p,&bytes,MEM_RELEASE)==BUSY);CHECK(CloseHandle(real));
    CHECK(publish(id,4,0x12345678)==S_OK&&publish(second,65532,0x87654321)==S_OK);
    CHECK(((uint32_t *)base)[0]==0&&((uint32_t *)base)[1]==0x12345678&&
          ((uint32_t *)base)[2]==0&&((uint32_t *)base)[16382]==0&&((uint32_t *)base)[16383]==0x87654321);
    CHECK(release(id)==S_OK&&vm(4,id,0,0,NULL)==UNKNOWN);
    CHECK(!VirtualFree(base,0,MEM_RELEASE)&&GetLastError()==ERROR_BUSY);
    CHECK(release(second)==S_OK);
    CHECK(!VirtualFree((char *)base+4096,4096,MEM_DECOMMIT)&&GetLastError()==ERROR_BUSY);
    CHECK(VirtualFree(base,0,MEM_RELEASE));
    CHECK(VirtualQuery(base,&m,sizeof(m))==sizeof(m)&&m.State==MEM_FREE);
    /* Verify an exact address reused by an ordinary allocation is not admitted. */
    plain=VirtualAlloc(base,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(plain==base&&acquire((uintptr_t)plain,65536,&id)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(vm(4,second,0,0,NULL)==UNKNOWN&&((uint32_t *)plain)[0]==0);
    CHECK(VirtualFree(plain,0,MEM_RELEASE));
    if(automatic)puts("V07 WINE VM AUTO ACTIVATION PASS first_allocation=1 explicit_enable=0");
    puts("V07 WINE VM NATIVE PASS win32=4 native=6 process_handle=1 guards=1 leases=2 reuse=1 release=1");
    return 0;
}
