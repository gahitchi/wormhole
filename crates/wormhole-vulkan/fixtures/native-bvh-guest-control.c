/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>
#define REQUIRE(x) do{if(!(x)){fprintf(stderr,"BVH GUEST CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
typedef HRESULT (WINAPI *Create)(void *,const void *,const GUID *,void **);
typedef void *(WINAPI *Construct)(void *,void *,bool);
typedef void (WINAPI *Destroy)(void *);
typedef void (WINAPI *Query)(const void *,const void *,const void *,void *);
typedef ULONG (WINAPI *Release)(void *);
int main(void){
    HMODULE d=LoadLibraryW(L"d3d12_xs.dll"),b=LoadLibraryW(L"XboxBvhBuilder.dll");REQUIRE(d&&b);
    Create create=(Create)(void*)GetProcAddress(d,"D3D12XboxCreateDevice");
    Construct construct=(Construct)(void*)GetProcAddress(b,MAKEINTRESOURCEA(1));
    Destroy destroy=(Destroy)(void*)GetProcAddress(b,MAKEINTRESOURCEA(2));
    Query query=(Query)(void*)GetProcAddress(b,MAKEINTRESOURCEA(7));REQUIRE(create&&construct&&destroy&&query);
    const GUID iid={0x189819f1,0x1db6,0x4b57,{0xbe,0x54,0x18,0x21,0x33,0x9b,0x85,0xf7}};
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *device=NULL;
    REQUIRE(create(NULL,params,&iid,&device)==S_OK&&device);
    uint64_t builder[3]={0};REQUIRE(construct(builder,device,true)==builder);
    // Raw ABI records independently initialized by offset, not the implementation's types.
    uint64_t geo[7]={0};uint32_t one=1,format=6,vertices=3;
    memcpy((unsigned char*)geo+4,&one,4);memcpy((unsigned char*)geo+20,&format,4);memcpy((unsigned char*)geo+28,&vertices,4);geo[6]=12;
    struct {uint32_t type,flags,count,layout;void *g;} inputs={1,6,1,0,geo};
    uint64_t out[3]={0};query(builder,&inputs,NULL,out);
    REQUIRE(out[0]>=256&&out[0]%256==0&&out[1]>0&&out[2]==0);
    inputs.flags=1;query(builder,&inputs,NULL,out);REQUIRE(!(out[0]|out[1]|out[2]));
    inputs.flags=6;inputs.count=2;query(builder,&inputs,NULL,out);REQUIRE(!(out[0]|out[1]|out[2]));
    destroy(builder);REQUIRE(builder[0]==0);void **vt=*(void ***)device;REQUIRE(((Release)vt[2])(device)==0);
    FreeLibrary(b);FreeLibrary(d);puts("V07 NATIVE BVH GUEST PASS constructor=1 prebuild=1 invalid=2 lifetime=1");return 0;
}
