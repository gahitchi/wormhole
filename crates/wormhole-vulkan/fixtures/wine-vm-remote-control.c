/* SPDX-License-Identifier: GPL-3.0-only */
/* Parent/child control of Wine VM ownership. Only this fixture's child
 * process and its own explicitly allocated synthetic page are accessed. */
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>
typedef void (WINAPI *Slot)(void);
typedef LONG (WINAPI *Vm)(ULONG,ULONGLONG,ULONG,ULONG,ULONGLONG *);
typedef LONG (WINAPI *NtFree)(HANDLE,void **,SIZE_T *,ULONG);
typedef LONG (WINAPI *NtProtect)(HANDLE,void **,SIZE_T *,ULONG,ULONG *);
typedef LONG (WINAPI *NtAlloc)(HANDLE,void **,ULONG_PTR,SIZE_T *,ULONG,ULONG);
#define GET(m,n,t) ((t)(Slot)GetProcAddress(m,n))
#define BUSY ((LONG)0x80000011u)
#define UNKNOWN ((LONG)0xc0000225u)
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V07 WINE VM REMOTE FAIL line=%d error=%lu\n",__LINE__,(unsigned long)GetLastError());return 1;}}while(0)
static int pipe_send_exact(HANDLE pipe,const void *data,DWORD size){
    DWORD done=0;return WriteFile(pipe,data,size,&done,NULL)&&done==size;
}
static int pipe_receive_exact(HANDLE pipe,HANDLE child,void *data,DWORD size){
    ULONGLONG start=GetTickCount64();
    DWORD available=0,done=0;
    while(GetTickCount64()-start<10000){
        if(!PeekNamedPipe(pipe,NULL,0,NULL,&available,NULL))return 0;
        if(available>=size)return ReadFile(pipe,data,size,&done,NULL)&&done==size;
        if(WaitForSingleObject(child,10)!=WAIT_TIMEOUT)return 0;
    }
    return 0;
}
static int child_main(Vm vm,HANDLE pipe,HANDLE advance){
    ULONGLONG base=0,cookie=0;
    CHECK(vm(1,0,0,0,&base)==0&&base);
    CHECK(vm(2,base,0,0,&cookie)==0&&cookie);
    CHECK(pipe_send_exact(pipe,&base,sizeof(base)));
    CHECK(WaitForSingleObject(advance,10000)==WAIT_OBJECT_0);
    CHECK(vm(4,cookie,4,0x12345678,NULL)==0);
    uint32_t *p=(uint32_t *)(uintptr_t)base;
    CHECK(!p[0]&&p[1]==0x12345678&&!p[2]);
    CHECK(vm(3,cookie,0,0,NULL)==0);
    CHECK(vm(4,cookie,4,0,NULL)==UNKNOWN);
    uint32_t ack=1;CHECK(pipe_send_exact(pipe,&ack,sizeof(ack)));
    CHECK(WaitForSingleObject(advance,10000)==WAIT_OBJECT_0);
    MEMORY_BASIC_INFORMATION m={0};
    CHECK(VirtualQuery(p,&m,sizeof(m))==sizeof(m)&&m.State==MEM_FREE);
    return 0;
}
static int parent_control(Vm vm,HANDLE child,HANDLE pipe,HANDLE advance){
    (void)vm;
    ULONGLONG base=0;CHECK(pipe_receive_exact(pipe,child,&base,sizeof(base))&&base&&!(base&65535));
    HMODULE n=GetModuleHandleW(L"ntdll.dll");
    NtFree nf=GET(n,"NtFreeVirtualMemory",NtFree);
    NtProtect np=GET(n,"NtProtectVirtualMemory",NtProtect);
    NtAlloc na=GET(n,"NtAllocateVirtualMemory",NtAlloc);
    CHECK(nf&&np&&na);
    void *p=(void *)(uintptr_t)base;SIZE_T bytes=0;ULONG prev=0;
    LONG s=nf(child,&p,&bytes,MEM_RELEASE);
    fprintf(stderr,"V07 REMOTE NATIVE RELEASE status=%08lx\n",(unsigned long)(uint32_t)s);
    CHECK(s==BUSY);
    p=(void *)(uintptr_t)(base+4096);bytes=4096;
    CHECK(nf(child,&p,&bytes,MEM_DECOMMIT)==BUSY);
    p=(void *)(uintptr_t)base;bytes=4096;
    CHECK(np(child,&p,&bytes,PAGE_READONLY,&prev)==BUSY);
    p=(void *)(uintptr_t)base;bytes=4096;
    CHECK(na(child,&p,0,&bytes,MEM_RESET,PAGE_READWRITE)==BUSY);
    CHECK(!VirtualFreeEx(child,(void *)(uintptr_t)base,0,MEM_RELEASE)&&GetLastError()==ERROR_BUSY);
    DWORD old=0;CHECK(!VirtualProtectEx(child,(void *)(uintptr_t)base,4096,PAGE_NOACCESS,&old)&&GetLastError()==ERROR_BUSY);
    CHECK(SetEvent(advance));
    uint32_t ack=0;CHECK(pipe_receive_exact(pipe,child,&ack,sizeof(ack))&&ack==1);
    p=(void *)(uintptr_t)base;bytes=0;CHECK(nf(child,&p,&bytes,MEM_RELEASE)==0);
    CHECK(SetEvent(advance));
    CHECK(WaitForSingleObject(child,10000)==WAIT_OBJECT_0);
    DWORD exit_code=1;CHECK(GetExitCodeProcess(child,&exit_code)&&!exit_code);
    puts("V07 WINE VM REMOTE PASS native=4 win32=2 guards=1 retired=1");
    return 0;
}
int wmain(int argc,wchar_t **argv){
    HMODULE n=GetModuleHandleW(L"ntdll.dll");
    Vm vm=GET(n,"wine_wh_vm_control_v1",Vm);
    ULONGLONG version=0;CHECK(vm&&vm(0,0,0,0,&version)==0&&version==UINT64_C(0x5748564d00000001));
    if(argc==4&&!wcscmp(argv[1],L"--child")){
        return child_main(vm,(HANDLE)(uintptr_t)wcstoull(argv[2],NULL,16),
                          (HANDLE)(uintptr_t)wcstoull(argv[3],NULL,16));
    }
    CHECK(argc==1);
    SECURITY_ATTRIBUTES sa={sizeof(sa),NULL,TRUE};
    HANDLE read_pipe=NULL,write_pipe=NULL;
    CHECK(CreatePipe(&read_pipe,&write_pipe,&sa,0));
    CHECK(SetHandleInformation(read_pipe,HANDLE_FLAG_INHERIT,0));
    HANDLE advance=CreateEventW(&sa,FALSE,FALSE,NULL);CHECK(advance);
    wchar_t exe[4096],cmd[8192];
    DWORD len=GetModuleFileNameW(NULL,exe,4096);CHECK(len&&len<4096);
    int count=swprintf(cmd,8192,L"\"%ls\" --child %llx %llx",exe,
                      (unsigned long long)(uintptr_t)write_pipe,(unsigned long long)(uintptr_t)advance);
    CHECK(count>0&&count<8192);
    STARTUPINFOW si={0};si.cb=sizeof(si);PROCESS_INFORMATION pi={0};
    CHECK(CreateProcessW(exe,cmd,NULL,NULL,TRUE,0,NULL,NULL,&si,&pi));
    CloseHandle(pi.hThread);CloseHandle(write_pipe);
    int rc=parent_control(vm,pi.hProcess,read_pipe,advance);
    if(rc){TerminateProcess(pi.hProcess,1);WaitForSingleObject(pi.hProcess,5000);}
    CloseHandle(pi.hProcess);CloseHandle(advance);CloseHandle(read_pipe);
    return rc;
}
