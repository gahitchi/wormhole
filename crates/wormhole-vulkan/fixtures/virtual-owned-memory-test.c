/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/virtual-owned-memory.h"
#include <stdio.h>
#define CHECK(x) do { if(!(x)){fprintf(stderr,"owned memory failed line %d\n",__LINE__);return 1;} }while(0)
typedef struct { WhVmService *service; WhVmOwned owned; HANDLE start,done; HRESULT result; } Race;
static DWORD WINAPI attempt_free(void *arg){
    Race *r=arg;
    if(WaitForSingleObject(r->start,5000)!=WAIT_OBJECT_0)return 1;
    r->result=wh_vm_owned_free(r->service,r->owned);
    SetEvent(r->done);return 0;
}
int main(void){
    static WhVmService service;
    WhVmOwned owned={0},next={0};WhVmLease a={0},b={0},bad={0};
    CHECK(wh_vm_owned_allocate(&service,0,&owned)==E_INVALIDARG);
    CHECK(wh_vm_owned_allocate(&service,WH_VM_MAX_BYTES+WH_VM_PAGE,&owned)==E_INVALIDARG);
    CHECK(wh_vm_owned_allocate(&service,2*WH_VM_PAGE,&owned)==S_OK);
    CHECK(owned.base%WH_VM_PAGE==0&&owned.generation);
    uint32_t *words=(uint32_t *)(uintptr_t)owned.base;
    CHECK(words[0]==0&&words[WH_VM_PAGE/4]==0);
    CHECK(wh_vm_owned_acquire(&service,owned.base,WH_VM_PAGE,&a)==S_OK);
    CHECK(wh_vm_owned_acquire(&service,owned.base+WH_VM_PAGE,WH_VM_PAGE,&b)==S_OK);
    CHECK(wh_vm_owned_acquire(&service,owned.base+WH_VM_PAGE,2*WH_VM_PAGE,&bad)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(wh_vm_owned_write_dword(&service,a.id,WH_VM_PAGE-4,0xdeadbeef)==S_OK);
    CHECK(wh_vm_owned_write_dword(&service,b.id,0,0x12345678)==S_OK);
    CHECK(words[WH_VM_PAGE/4-2]==0&&words[WH_VM_PAGE/4-1]==0xdeadbeef&&words[WH_VM_PAGE/4]==0x12345678&&words[WH_VM_PAGE/4+1]==0);
    CHECK(wh_vm_owned_write_dword(&service,a.id,WH_VM_PAGE,0)==E_INVALIDARG);
    CHECK(wh_vm_owned_write_dword(&service,a.id,1,0)==E_INVALIDARG);
    CHECK(wh_vm_owned_write_dword(&service,a.id,UINT64_MAX-3,0)==E_INVALIDARG);
    WhVmOwned wrong=owned;wrong.bytes=WH_VM_PAGE;
    CHECK(wh_vm_owned_free(&service,wrong)==E_INVALIDARG);
    Race race={&service,owned,CreateEventW(NULL,TRUE,FALSE,NULL),CreateEventW(NULL,TRUE,FALSE,NULL),E_FAIL};
    CHECK(race.start&&race.done);
    HANDLE thread=CreateThread(NULL,0,attempt_free,&race,0,NULL);CHECK(thread);
    CHECK(SetEvent(race.start));
    CHECK(WaitForSingleObject(race.done,5000)==WAIT_OBJECT_0);
    CHECK(race.result==HRESULT_FROM_WIN32(ERROR_BUSY));
    CHECK(WaitForSingleObject(thread,5000)==WAIT_OBJECT_0);
    DWORD exit_code=1;CHECK(GetExitCodeThread(thread,&exit_code)&&exit_code==0);
    CloseHandle(thread);CloseHandle(race.start);CloseHandle(race.done);
    CHECK(wh_vm_owned_release(&service,a.id)==S_OK);
    CHECK(wh_vm_owned_write_dword(&service,a.id,0,1)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(wh_vm_owned_free(&service,owned)==HRESULT_FROM_WIN32(ERROR_BUSY));
    CHECK(wh_vm_owned_release(&service,b.id)==S_OK);
    CHECK(wh_vm_owned_free(&service,owned)==S_OK);
    MEMORY_BASIC_INFORMATION m={0};
    CHECK(VirtualQuery((void *)(uintptr_t)owned.base,&m,sizeof(m))==sizeof(m)&&m.State==MEM_FREE);
    CHECK(wh_vm_owned_free(&service,owned)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(wh_vm_owned_allocate(&service,WH_VM_PAGE,&next)==S_OK&&next.generation!=owned.generation);
    CHECK(wh_vm_owned_acquire(&service,next.base,next.bytes,&bad)==S_OK&&bad.id!=a.id&&bad.id!=b.id);
    CHECK(wh_vm_owned_write_dword(&service,a.id,0,1)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(wh_vm_owned_release(&service,bad.id)==S_OK);
    CHECK(wh_vm_owned_free(&service,next)==S_OK);
    puts("V07 VIRTUAL OWNED MEMORY PASS bounds=1 guards=1 busy=1 stale=1 release=1 thread=1");
    return 0;
}
