/* SPDX-License-Identifier: GPL-3.0-only */
/* PUBLIC TEST ONLY. Never stage this DLL in a title installation. */
#include "xmem-backing.h"
#include <string.h>
typedef struct {uint64_t va,physical,notes,bytes;} Page;
typedef struct {uint64_t cookie,va;} Hold;
static Page pages[8];
static Hold holds[64];
static uint64_t next_cookie=1,acquired,released,invalid;
static Page *find(uint64_t va){for(unsigned i=0;i<8;i++)if(pages[i].va==va)return &pages[i];return NULL;}
static int active(uint64_t va){for(unsigned i=0;i<64;i++)if(holds[i].cookie&&holds[i].va==va)return 1;return 0;}
__declspec(dllexport) BOOL WINAPI fixture_map(uint64_t va,uint64_t physical){
    if(!va||va%WH_PAGE||!physical||physical%WH_PAGE||active(va))return FALSE;
    Page *p=find(va);
    if(!p)for(unsigned i=0;i<8;i++)if(!pages[i].va){p=&pages[i];break;}
    if(!p)return FALSE;
    p->va=va;p->physical=physical;return TRUE;
}
__declspec(dllexport) uint64_t WINAPI fixture_stat(unsigned kind,uint64_t va){
    Page *p=find(va);
    switch(kind){case 0:return acquired;case 1:return released;case 2:return invalid;
        case 3:return p?p->notes:0;case 4:return p?p->bytes:0;default:return UINT64_MAX;}
}
__declspec(dllexport) BOOL WINAPI TuxBoxAcquirePhysicalAccess(uint64_t va,uint64_t bytes,WhBackingRun *runs,uint32_t *count,uint64_t *cookie){
    Page *p=find(va);
    if(!p){SetLastError(ERROR_NOT_FOUND);return FALSE;}
    if(bytes!=WH_PAGE||!runs||!count||!*count||!cookie){SetLastError(ERROR_INVALID_PARAMETER);return FALSE;}
    for(unsigned i=0;i<64;i++)if(!holds[i].cookie){
        holds[i]=(Hold){next_cookie++,va};*cookie=holds[i].cookie;
        runs[0]=(WhBackingRun){p->physical,WH_PAGE};*count=1;acquired++;return TRUE;
    }
    SetLastError(ERROR_BUSY);return FALSE;
}
__declspec(dllexport) void WINAPI TuxBoxReleasePhysicalBacking(uint64_t cookie){
    for(unsigned i=0;i<64;i++)if(cookie&&holds[i].cookie==cookie){holds[i]=(Hold){0};released++;return;}
    invalid++;
}
__declspec(dllexport) void WINAPI TuxBoxNotePhysicalWrite(uint64_t va,uint64_t bytes){
    uint64_t base=va&~(WH_PAGE-1);Page *p=find(base);
    if(!p||!active(base)||!bytes||bytes>WH_PAGE-(va-base)){invalid++;return;}
    p->notes++;p->bytes+=bytes;
}
