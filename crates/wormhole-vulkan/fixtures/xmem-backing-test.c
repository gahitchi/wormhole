/* SPDX-License-Identifier: GPL-3.0-only */
#include "xmem-backing.h"
#include <stdio.h>
typedef void (WINAPI *Slot)(void);
typedef void (WINAPI *Configure)(unsigned);
typedef unsigned (WINAPI *Counter)(void);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
int main(void){
    WhBacking b={0};uint64_t base=UINT64_C(0x10000);
    CHECK(FAILED(wh_backing_acquire(base,WH_PAGE,&b))&&!b.module);
    HMODULE m=LoadLibraryW(L"xmem.dll");CHECK(m);
    Configure configure=(Configure)(Slot)GetProcAddress(m,"fixture_configure");
    Counter acquired=(Counter)(Slot)GetProcAddress(m,"fixture_acquired"),released=(Counter)(Slot)GetProcAddress(m,"fixture_released"),attempts=(Counter)(Slot)GetProcAddress(m,"fixture_attempts");
    CHECK(configure&&acquired&&released&&attempts);
    configure(0);CHECK(!wh_backing_acquire(base,WH_PAGE*2,&b)&&b.count==1&&acquired()==1&&released()==0);
    CHECK(wh_backing_acquire(base,WH_PAGE,&b)==E_INVALIDARG);
    WhBackingRun pieces[16]={{0}};uint32_t n=16;
    CHECK(!wh_backing_project(&b,base+4,16,pieces,&n)&&n==1&&pieces[0].address==0x100004&&pieces[0].bytes==16);
    wh_backing_release(&b);wh_backing_release(&b);CHECK(released()==1&&!b.module);
    configure(1);CHECK(!wh_backing_acquire(base,WH_PAGE*10,&b)&&b.count==10&&attempts()==2);
    n=1;pieces[0]=(WhBackingRun){123,456};
    CHECK(wh_backing_project(&b,base+WH_PAGE-4,8,pieces,&n)==HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)&&n==2&&pieces[0].address==123&&pieces[0].bytes==456);
    n=16;CHECK(!wh_backing_project(&b,base+WH_PAGE-4,8,pieces,&n)&&n==2&&pieces[0].address==0x20fffc&&pieces[0].bytes==4&&pieces[1].address==0x220000&&pieces[1].bytes==4);
    CHECK(wh_backing_project(&b,base+WH_PAGE*10-4,8,pieces,&n)==E_INVALIDARG);
    wh_backing_release(&b);CHECK(released()==2);
    configure(2);CHECK(wh_backing_acquire(base,WH_PAGE*2,&b)==E_INVALIDARG&&!b.module&&released()==3);
    configure(3);CHECK(wh_backing_acquire(base,WH_PAGE,&b)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND)&&!b.module&&released()==3);
    configure(4);CHECK(wh_backing_acquire(base,WH_PAGE,&b)==E_INVALIDARG&&!b.module&&released()==4);
    configure(5);CHECK(wh_backing_acquire(base,WH_PAGE*2,&b)==E_INVALIDARG&&!b.module&&released()==5);
    CHECK(wh_backing_acquire(base+1,WH_PAGE,&b)==E_INVALIDARG&&wh_backing_acquire(base,WH_PAGE*257,&b)==E_INVALIDARG);
    CHECK(acquired()==released()&&released()==5);
    puts("V06L XMEM HOLD PASS contiguous=1 scattered=10 retry=1 holds_released=5");
    Counter accesses=(Counter)(Slot)GetProcAddress(m,"fixture_access_attempts");CHECK(accesses&&accesses()==0);
    configure(1);
    CHECK(!wh_access_acquire(base,WH_PAGE*10,&b)&&b.count==10&&attempts()==1&&accesses()==1);
    n=16;CHECK(!wh_backing_project(&b,base+WH_PAGE-4,8,pieces,&n)&&n==2&&pieces[0].bytes==4&&pieces[1].bytes==4);
    wh_backing_release(&b);CHECK(acquired()==released()&&released()==6);
    configure(8);CHECK(wh_access_acquire(base,WH_PAGE*2,&b)==E_INVALIDARG&&!b.module&&accesses()==2&&released()==7);
    configure(2);CHECK(wh_access_acquire(base,WH_PAGE*2,&b)==E_INVALIDARG&&!b.module&&released()==8);
    CHECK(acquired()==released());
    FreeLibrary(m);puts("V02G XMEM ACCESS PASS dense=10 hole_rejected=1 malformed_rejected=1 holds_released=3");
    WhMapping first={0},alias={0},adjacent={0},fresh={0};
    CHECK(!wh_mapping_attach(&first,base,2*WH_PAGE));
    CHECK(!wh_mapping_attach(&alias,base+WH_PAGE,WH_PAGE));
    CHECK(!wh_mapping_attach(&adjacent,base+2*WH_PAGE,WH_PAGE));
    CHECK(wh_mapping_attach(&first,base,WH_PAGE)==E_INVALIDARG);
    wh_mapping_invalidate(base+3*WH_PAGE,WH_PAGE);
    CHECK(wh_mapping_live(&first)&&wh_mapping_live(&alias)&&wh_mapping_live(&adjacent));
    wh_mapping_invalidate(base+WH_PAGE,WH_PAGE);
    CHECK(!wh_mapping_live(&first)&&!wh_mapping_live(&alias)&&wh_mapping_live(&adjacent));
    wh_mapping_detach(&first);wh_mapping_detach(&first);wh_mapping_detach(&alias);
    CHECK(!wh_mapping_attach(&fresh,base,WH_PAGE)&&wh_mapping_live(&fresh));
    wh_mapping_invalidate(UINT64_MAX,2);
    CHECK(!wh_mapping_live(&fresh)&&!wh_mapping_live(&adjacent));
    wh_mapping_detach(&fresh);wh_mapping_detach(&adjacent);
    CHECK(!wh_mapping_live(&fresh)&&!wh_mapping_live(&adjacent));
    puts("V02I MAPPING PASS disjoint=1 overlap=2 adjacent=1 fresh=1 malformed=1");return 0;
}
