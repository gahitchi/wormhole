/* SPDX-License-Identifier: GPL-3.0-only */
#define INITGUID
#include <windows.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#define REQUIRE(x) do{if(!(x)){fprintf(stderr,"QUERY CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
typedef HRESULT (WINAPI *Create)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateHeap)(void *,const D3D12_QUERY_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *Query)(void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
int main(void){
 HMODULE m=LoadLibraryW(L"d3d12_xs.dll");REQUIRE(m);
 Create create=(Create)(void*)GetProcAddress(m,"D3D12XboxCreateDevice");REQUIRE(create);
 uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
 REQUIRE(create(NULL,params,&IID_ID3D12Device,&dev)==S_OK&&dev);
 void **vt=*(void ***)dev;CreateHeap make=(CreateHeap)vt[39];
 D3D12_QUERY_HEAP_DESC desc={D3D12_QUERY_HEAP_TYPE_TIMESTAMP,64,0};void *q=NULL,*other=NULL;
 REQUIRE(make(dev,&desc,&IID_ID3D12QueryHeap,&q)==S_OK&&q);
 void **qv=*(void ***)q;REQUIRE(((Query)qv[0])(q,&IID_ID3D12Pageable,&other)==S_OK&&other==q);REQUIRE(((Release)qv[2])(other)==1);
 REQUIRE(((Query)qv[7])(q,&IID_ID3D12Device,&other)==S_OK&&other==dev);REQUIRE(((Release)vt[2])(other)==2);
 desc.Type=D3D12_QUERY_HEAP_TYPE_OCCLUSION;desc.Count=4;void *occlusion=NULL;REQUIRE(make(dev,&desc,&IID_ID3D12QueryHeap,&occlusion)==S_OK&&occlusion);
 desc.Count=0;other=(void*)1;REQUIRE(make(dev,&desc,&IID_ID3D12QueryHeap,&other)==E_INVALIDARG&&!other);
 desc.Count=4;desc.NodeMask=2;REQUIRE(make(dev,&desc,&IID_ID3D12QueryHeap,&other)==E_INVALIDARG&&!other);
 desc.NodeMask=0;REQUIRE(make(dev,&desc,&IID_ID3D12Resource,&other)==E_NOINTERFACE&&!other);
 REQUIRE(((Release)vt[2])(dev)==2);REQUIRE(((Release)qv[2])(q)==0);
 REQUIRE(((Release)(*(void***)occlusion)[2])(occlusion)==0);FreeLibrary(m);
 puts("V07 QUERY HEAP PASS pools=2 invalid=3 interfaces=2 lifetime=1");return 0;
}
