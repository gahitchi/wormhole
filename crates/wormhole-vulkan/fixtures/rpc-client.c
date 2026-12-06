/* SPDX-License-Identifier: GPL-3.0-only */
#include "rpc-client.h"
#include "../../../guest/rpc-timeout.h"
#include <stdlib.h>
#include <string.h>
#define MAX_BYTES (16u*1024u*1024u)
void wh_put32(uint8_t *p,uint32_t v){for(unsigned i=0;i<4;i++)p[i]=(uint8_t)(v>>(i*8));}
void wh_put64(uint8_t *p,uint64_t v){for(unsigned i=0;i<8;i++)p[i]=(uint8_t)(v>>(i*8));}
uint64_t wh_get64(const uint8_t *p){uint64_t v=0;for(unsigned i=0;i<8;i++)v|=(uint64_t)p[i]<<(i*8);return v;}
uint32_t wh_get32(const uint8_t *p){uint32_t v=0;for(unsigned i=0;i<4;i++)v|=(uint32_t)p[i]<<(i*8);return v;}
static int send_all(SOCKET s,const void *data,size_t n){
    const char *p=data;
    while(n){int r=send(s,p,(int)n,0);if(r<=0)return 0;p+=r;n-=(size_t)r;}return 1;
}
/* Scatter/gather keeps the existing wire bytes but avoids a separate
 * send for the header. Winsock may report a partial write; advance across
 * both buffers without duplicating or skipping bytes. */
static int send_parts(SOCKET s,WSABUF *buffers,DWORD count){
    DWORD first=0;
    while(first<count){
        DWORD sent=0;
        if(WSASend(s,buffers+first,count-first,&sent,0,NULL,NULL)||!sent)return 0;
        while(first<count&&sent>=buffers[first].len){
            sent-=buffers[first].len;first++;
        }
        if(first==count)return sent==0;
        buffers[first].buf+=sent;buffers[first].len-=sent;
    }
    return 1;
}
static int send_frame(SOCKET s,uint8_t head[8],const void *body,size_t n){
    WSABUF buffers[2]={{8,(CHAR *)head},{(ULONG)n,(CHAR *)body}};
    return send_parts(s,buffers,n?2:1);
}
static int recv_all(SOCKET s,void *data,size_t n){
    char *p=data;
    while(n){int r=recv(s,p,(int)n,0);if(r<=0)return 0;p+=r;n-=(size_t)r;}return 1;
}
static int hexval(char c){if(c>='0'&&c<='9')return c-'0';if(c>='a'&&c<='f')return c-'a'+10;return -1;}
static int32_t receive_mode(WhRpc *rpc,void *out,size_t n,int private_output){
    uint8_t head[8];
    if(!recv_all(rpc->socket,head,8))goto broken;
    int32_t status=(int32_t)wh_get32(head);uint32_t length=wh_get32(head+4);
    if(status){if(length!=0)goto broken;return status;}
    if(length!=n)goto broken;
    if(n&&private_output){
        /* Caller owns unpublished scratch and discards it on any error. */
        if(!recv_all(rpc->socket,out,n))goto broken;
    }else if(n){
        /* Commit caller memory only after the entire response arrives. */
        uint8_t small[256];
        void *tmp=n<=sizeof(small)?small:malloc(n);if(!tmp)goto broken;
        int ok=recv_all(rpc->socket,tmp,n);
        if(ok)memcpy(out,tmp,n);
        if(tmp!=small)free(tmp);
        if(!ok)goto broken;
    }
    return 0;
broken:
    closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;return -3;
}
static int32_t receive(WhRpc *rpc,void *out,size_t n){return receive_mode(rpc,out,n,0);}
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
    DWORD timeout=WH_RPC_NORMAL_TIMEOUT_MS;
    int no_delay=1;
    if(setsockopt(rpc->socket,SOL_SOCKET,SO_RCVTIMEO,(const char *)&timeout,sizeof(timeout))||
       setsockopt(rpc->socket,SOL_SOCKET,SO_SNDTIMEO,(const char *)&timeout,sizeof(timeout))||
       setsockopt(rpc->socket,IPPROTO_TCP,TCP_NODELAY,(const char *)&no_delay,sizeof(no_delay)))goto fail;
    struct sockaddr_in addr;memset(&addr,0,sizeof(addr));addr.sin_family=AF_INET;
    addr.sin_port=htons((unsigned short)p);addr.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
    const char *arena=getenv("WORMHOLE_NATIVE_ARENA");
    if(arena&&*arena){
        HANDLE file=CreateFileA(arena,GENERIC_READ|GENERIC_WRITE,FILE_SHARE_READ|FILE_SHARE_WRITE,NULL,OPEN_EXISTING,FILE_ATTRIBUTE_NORMAL,NULL);
        if(file==INVALID_HANDLE_VALUE)goto fail;
        LARGE_INTEGER size;
        if(!GetFileSizeEx(file,&size)||size.QuadPart!=MAX_BYTES){CloseHandle(file);goto fail;}
        HANDLE mapping=CreateFileMappingW(file,NULL,PAGE_READWRITE,0,0,NULL);CloseHandle(file);
        if(!mapping)goto fail;
        rpc->arena=MapViewOfFile(mapping,FILE_MAP_READ|FILE_MAP_WRITE,0,0,MAX_BYTES);CloseHandle(mapping);
        if(!rpc->arena)goto fail;
    }
    if(connect(rpc->socket,(struct sockaddr *)&addr,sizeof(addr))||
       !send_all(rpc->socket,hello,sizeof(hello))||receive(rpc,NULL,0))goto fail;
    return 1;
fail:
    wh_rpc_disconnect(rpc);return 0;
}
/* Upload directly from caller-owned bytes. The entire transfer remains
 * synchronous under the same channel lock. No pointer crosses the wire,
 * and the socket-only path sends the exact original opcode 11 frame. */
int32_t wh_rpc_upload(WhRpc *rpc,uint64_t buffer,uint64_t offset,const void *data,size_t n){
    if(!rpc->ready||!data||!n||n>MAX_BYTES)return -1;
    EnterCriticalSection(&rpc->lock);
    int32_t status=-3;
    if(rpc->socket!=INVALID_SOCKET){
        uint8_t head[8],meta[20];
        wh_put64(meta,buffer);wh_put64(meta+8,offset);
        int sent;
        if(rpc->arena){
            memcpy(rpc->arena,data,n);
            MemoryBarrier();
            wh_put32(meta+16,(uint32_t)n);
            wh_put32(head,30);wh_put32(head+4,20);
            sent=send_frame(rpc->socket,head,meta,20);
        }else{
            wh_put32(head,11);wh_put32(head+4,(uint32_t)(n+16));
            WSABUF parts[3]={{8,(CHAR *)head},{16,(CHAR *)meta},{(ULONG)n,(CHAR *)data}};
            sent=send_parts(rpc->socket,parts,3);
        }
        if(sent)status=receive(rpc,NULL,0);
        else{closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;}
    }
    LeaveCriticalSection(&rpc->lock);return status;
}
static int32_t call_mode(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n,int private_output){
    if(!rpc->ready||n>MAX_BYTES+16||out_n>MAX_BYTES||(!body&&n)||(!out&&out_n))return -1;
    if(op==11&&n>16&&!out_n){
        const uint8_t *bytes=body;
        return wh_rpc_upload(rpc,wh_get64(bytes),wh_get64(bytes+8),bytes+16,n-16);
    }
    uint8_t head[8];int shared_read=0;
    EnterCriticalSection(&rpc->lock);
    int32_t status=-3;
    if(rpc->socket!=INVALID_SOCKET){
        /* Transfer only payload bytes through the file-backed mapping.
           The control socket serializes access and acknowledges ownership. */
        if(rpc->arena&&op==12&&n==20&&out_n&&wh_get32((const uint8_t *)body+16)==out_n){
            op=31;shared_read=1;
        }
        // A compiler-bearing request may include admission waits as well
        // as translation and validation. Do not poison a healthy channel
        // just because ordinary RPC inactivity bounds are shorter.
        const char *normalize=getenv("WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE");
        DWORD timeout=wh_rpc_response_timeout(op,
            getenv("WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT")!=NULL,
            getenv("WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT")!=NULL,
            getenv("WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT")!=NULL,
            normalize&&!strcmp(normalize,"1"));
        int compiler_wait=timeout!=WH_RPC_NORMAL_TIMEOUT_MS;
        if(compiler_wait&&setsockopt(rpc->socket,SOL_SOCKET,SO_RCVTIMEO,(const char *)&timeout,sizeof(timeout))){
            closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;LeaveCriticalSection(&rpc->lock);return -3;
        }
        wh_put32(head,op);wh_put32(head+4,(uint32_t)n);
        if(send_frame(rpc->socket,head,body,n)){
            status=receive_mode(rpc,shared_read?NULL:out,shared_read?0:out_n,private_output);
            if(!status&&shared_read){MemoryBarrier();memcpy(out,rpc->arena,out_n);}
        }else{closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;}
        if(compiler_wait&&rpc->socket!=INVALID_SOCKET){timeout=WH_RPC_NORMAL_TIMEOUT_MS;if(setsockopt(rpc->socket,SOL_SOCKET,SO_RCVTIMEO,(const char *)&timeout,sizeof(timeout))){closesocket(rpc->socket);rpc->socket=INVALID_SOCKET;status=-3;}}
    }
    LeaveCriticalSection(&rpc->lock);return status;
}
int32_t wh_rpc_call(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n){
    return call_mode(rpc,op,body,n,out,out_n,0);
}
int32_t wh_rpc_call_private(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n){
    if(!out||!out_n)return -1;
    return call_mode(rpc,op,body,n,out,out_n,1);
}
void wh_rpc_disconnect(WhRpc *rpc){
    if(!rpc->ready)return;
    if(rpc->socket!=INVALID_SOCKET)closesocket(rpc->socket);
    if(rpc->arena){UnmapViewOfFile(rpc->arena);rpc->arena=NULL;}
    DeleteCriticalSection(&rpc->lock);WSACleanup();rpc->ready=0;rpc->socket=INVALID_SOCKET;
}
