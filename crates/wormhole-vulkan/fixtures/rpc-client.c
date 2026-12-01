/* SPDX-License-Identifier: GPL-3.0-only */
#include "rpc-client.h"
#include <stdlib.h>
#include <string.h>
#define MAX_BYTES (16u*1024u*1024u)
void wh_put32(uint8_t *p,uint32_t v){for(unsigned i=0;i<4;i++)p[i]=(uint8_t)(v>>(i*8));}
void wh_put64(uint8_t *p,uint64_t v){for(unsigned i=0;i<8;i++)p[i]=(uint8_t)(v>>(i*8));}
uint64_t wh_get64(const uint8_t *p){uint64_t v=0;for(unsigned i=0;i<8;i++)v|=(uint64_t)p[i]<<(i*8);return v;}
static uint32_t get32(const uint8_t *p){uint32_t v=0;for(unsigned i=0;i<4;i++)v|=(uint32_t)p[i]<<(i*8);return v;}
static int send_all(SOCKET s,const void *data,size_t n){
    const char *p=data;
    while(n){int r=send(s,p,(int)n,0);if(r<=0)return 0;p+=r;n-=(size_t)r;}return 1;
}
static int recv_all(SOCKET s,void *data,size_t n){
    char *p=data;
    while(n){int r=recv(s,p,(int)n,0);if(r<=0)return 0;p+=r;n-=(size_t)r;}return 1;
}
static int hexval(char c){if(c>='0'&&c<='9')return c-'0';if(c>='a'&&c<='f')return c-'a'+10;return -1;}
static int32_t receive(WhRpc *rpc,void *out,size_t n){
    uint8_t head[8];
    if(!recv_all(rpc->socket,head,8))goto broken;
    int32_t status=(int32_t)get32(head);uint32_t length=get32(head+4);
    if(status){if(length!=0)goto broken;return status;}
    if(length!=n)goto broken;
    if(n){
        /* Commit caller memory only after the entire response arrives. */
        void *tmp=malloc(n);if(!tmp)goto broken;
        int ok=recv_all(rpc->socket,tmp,n);
        if(ok)memcpy(out,tmp,n);
        free(tmp);if(!ok)goto broken;
    }
    return 0;
broken:
    closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;return -3;
}
int wh_rpc_connect(WhRpc *rpc){
    const char *port=getenv("WORMHOLE_NATIVE_PORT"),*token=getenv("WORMHOLE_NATIVE_TOKEN");
    memset(rpc,0,sizeof(*rpc));rpc->socket=INVALID_SOCKET;
    if(!port||!token||strlen(token)!=64)return 0;
    char *end=NULL;unsigned long p=strtoul(port,&end,10);
    if(!*port||*end||p==0||p>65535)return 0;
    uint8_t hello[36]={'W','H','R','2'};
    for(unsigned i=0;i<32;i++){int a=hexval(token[i*2]),b=hexval(token[i*2+1]);if(a<0||b<0)return 0;hello[i+4]=(uint8_t)(a*16+b);}
    WSADATA wsa;if(WSAStartup(MAKEWORD(2,2),&wsa))return 0;
    InitializeCriticalSection(&rpc->lock);rpc->ready=1;
    rpc->socket=socket(AF_INET,SOCK_STREAM,IPPROTO_TCP);
    if(rpc->socket==INVALID_SOCKET)goto fail;
    DWORD timeout=30000;
    int no_delay=1;
    if(setsockopt(rpc->socket,SOL_SOCKET,SO_RCVTIMEO,(const char *)&timeout,sizeof(timeout))||
       setsockopt(rpc->socket,SOL_SOCKET,SO_SNDTIMEO,(const char *)&timeout,sizeof(timeout))||
       setsockopt(rpc->socket,IPPROTO_TCP,TCP_NODELAY,(const char *)&no_delay,sizeof(no_delay)))goto fail;
    struct sockaddr_in addr;memset(&addr,0,sizeof(addr));addr.sin_family=AF_INET;
    addr.sin_port=htons((unsigned short)p);addr.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
    if(connect(rpc->socket,(struct sockaddr *)&addr,sizeof(addr))||
       !send_all(rpc->socket,hello,sizeof(hello))||receive(rpc,NULL,0))goto fail;
    return 1;
fail:
    wh_rpc_disconnect(rpc);return 0;
}
int32_t wh_rpc_call(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n){
    if(!rpc->ready||n>MAX_BYTES+16||out_n>MAX_BYTES||(!body&&n)||(!out&&out_n))return -1;
    uint8_t head[8];wh_put32(head,op);wh_put32(head+4,(uint32_t)n);
    EnterCriticalSection(&rpc->lock);
    int32_t status=-3;
    if(rpc->socket!=INVALID_SOCKET){
        if(send_all(rpc->socket,head,8)&&send_all(rpc->socket,body,n))status=receive(rpc,out,out_n);
        else{closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;}
    }
    LeaveCriticalSection(&rpc->lock);return status;
}
void wh_rpc_disconnect(WhRpc *rpc){
    if(!rpc->ready)return;
    if(rpc->socket!=INVALID_SOCKET)closesocket(rpc->socket);
    DeleteCriticalSection(&rpc->lock);WSACleanup();rpc->ready=0;rpc->socket=INVALID_SOCKET;
}
