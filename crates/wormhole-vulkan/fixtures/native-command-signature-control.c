/* SPDX-License-Identifier: GPL-3.0-only */
#define INITGUID
#include <windows.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#define REQUIRE(x) do{if(!(x)){fprintf(stderr,"SIGNATURE CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
typedef HRESULT (WINAPI *Create)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *Make)(void *,const D3D12_COMMAND_SIGNATURE_DESC *,void *,const GUID *,void **);
typedef HRESULT (WINAPI *Query)(void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
int main(void){
 HMODULE m=LoadLibraryW(L"d3d12_xs.dll");REQUIRE(m);
 Create create=(Create)(void*)GetProcAddress(m,"D3D12XboxCreateDevice");REQUIRE(create);
 uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
 REQUIRE(create(NULL,params,&IID_ID3D12Device,&dev)==S_OK&&dev);
 void **vt=*(void ***)dev;Make make=(Make)vt[41];
 const UINT kinds[]={0,1,2,9,10,105,107},strides[]={16,20,12,104,12,12,16};
 D3D12_INDIRECT_ARGUMENT_DESC arg={0};D3D12_COMMAND_SIGNATURE_DESC desc={.NumArgumentDescs=1,.pArgumentDescs=&arg,.NodeMask=1};
 void *hold=NULL,*other=NULL;
 for(unsigned i=0;i<7;i++){
   arg.Type=(D3D12_INDIRECT_ARGUMENT_TYPE)kinds[i];desc.ByteStride=strides[i];void *obj=NULL;
   REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&obj)==S_OK&&obj);
   void **ov=*(void ***)obj;
   REQUIRE(((Query)ov[0])(obj,&IID_ID3D12Pageable,&other)==S_OK&&other==obj);
   REQUIRE(((Release)ov[2])(other)==1);
   if(i==0){hold=obj;REQUIRE(((Query)ov[7])(obj,&IID_ID3D12Device,&other)==S_OK&&other==dev);REQUIRE(((Release)vt[2])(other)==2);}
   else REQUIRE(((Release)ov[2])(obj)==0);
 }
 arg.Type=D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH;desc.ByteStride=12;
 other=(void*)1;REQUIRE(make(dev,NULL,NULL,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 desc.NumArgumentDescs=0;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 desc.NumArgumentDescs=2;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_NOTIMPL&&!other);
 desc.NumArgumentDescs=1;desc.ByteStride=8;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 desc.ByteStride=14;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 desc.ByteStride=12;desc.NodeMask=2;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 desc.NodeMask=0;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12Resource,&other)==E_NOINTERFACE&&!other);
 desc.pArgumentDescs=NULL;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 desc.pArgumentDescs=&arg;arg.Type=(D3D12_INDIRECT_ARGUMENT_TYPE)999;REQUIRE(make(dev,&desc,NULL,&IID_ID3D12CommandSignature,&other)==E_NOTIMPL&&!other);
 arg.Type=(D3D12_INDIRECT_ARGUMENT_TYPE)9;desc.ByteStride=104;REQUIRE(make(dev,&desc,hold,&IID_ID3D12CommandSignature,&other)==E_INVALIDARG&&!other);
 REQUIRE(((Release)vt[2])(dev)==1);REQUIRE(((Release)(*(void***)hold)[2])(hold)==0);
 FreeLibrary(m);puts("V07 COMMAND SIGNATURE PASS profiles=7 invalid=10 lifetime=1 execution_qualified=0");return 0;
}
