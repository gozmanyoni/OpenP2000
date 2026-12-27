/* SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (C) 2026 Yoni Gozman
 *
 * Car data for the P2000, BMW CIC v3.8 (build 04): passes on the CAN messages Linux asks for, as they are,
 * over the serial link there already is. It knows nothing of what they mean. mcu/PROTOCOL.md has the format.
 * Nothing is ever added to or changed on the car's bus. Own code and data only; the stock functions are
 * called at their v3.8 addresses.
 *
 * Linux -> MCU  16/C1  format, slots in all, first slot, then for each: key (4), interval (1), mask (1), value (1)
 * Linux -> MCU  16/C0  format, for how many seconds (0 stops it)
 * MCU -> Linux  16/41  what this application can do, once after each 13/59 (Linux says it is ready)
 * MCU -> Linux  16/42  format, then up to four of: key (4), age in s (1), length (1), bytes (length) */
#include <stdint.h>
typedef struct { uint32_t id, ext; uint8_t ide, rtr, dlc, d[8], fmi; } __attribute__((packed)) frame_t;
#define F(a,t) ((t)((a)|1))
#define stock_rx     F(0x08006b18, void(*)(frame_t*))
#define stock_rx2    F(0x08006f7a, void(*)(frame_t*))
#define stock_init   F(0x080070d6, void(*)(void))
#define stock_events F(0x08005fa4, void(*)(void))
#define stock_cmd    F(0x0800618c, void(*)(uint8_t*,int))
#define stock_send   F(0x080060d4, int(*)(uint8_t*))
#define stock_xor    F(0x080060b4, uint32_t(*)(uint8_t*,uint32_t))
#define TX_BUSY (*(volatile uint8_t*)(0x200026c8+0xfc))
#define READY   (*(volatile uint8_t*)0x20000010)
#define TICK50  (*(volatile uint8_t*)0x2000000d)   /* 2 ms count the main loop resets at 50 */
#define LOCK    __asm__ volatile("cpsid i":::"memory")
#define UNLOCK  __asm__ volatile("cpsie i":::"memory")
enum { FORMAT=2, MINOR=0, BUILD=4, SLOTS=32, BUSES=2,
  PAYLOAD=57,        /* the stock send buffer has 64 bytes; 7 of them are the frame's own */
  AGAIN=50 };        /* what does not come any more is told again this often, in 0.1 s, with its age */
typedef struct { volatile uint32_t key; volatile uint16_t age; volatile uint8_t every, mask, value, seen, fresh, len, d[8]; uint8_t since; } slot_t;
typedef struct { slot_t slot[SLOTS]; volatile uint16_t left; volatile uint8_t slots; uint8_t last, hello, due, turn; } state_t;
#define S (*(state_t*)0x20004000)                  /* above the stock stack top 0x20003ff8 */

__attribute__((used,section(".h.init"))) void hook_init(void){
  uint32_t *p=(uint32_t*)&S; for(unsigned i=0;i<(sizeof(state_t)+3)/4;i++) ((volatile uint32_t*)p)[i]=0;
  stock_init(); }

/* in the CAN interrupts, before the stock handler; each bus has its own keys, so the two never write the same slot */
static __attribute__((noinline)) void hear(frame_t *f,uint32_t bus){
  int n=f->dlc; if(f->rtr||n>8) return;
  uint32_t key=(f->ide?0x80000000|f->ext:f->id)|bus<<29;
  for(slot_t *s=S.slot,*e=s+S.slots;s<e;s++){
    if(s->key!=key || (s->mask && (!n || (f->d[0]&s->mask)!=s->value))) continue;
    for(int i=0;i<n;i++) s->d[i]=f->d[i];
    s->len=n; s->age=0; s->seen=s->fresh=1; } }
__attribute__((used,section(".h.rx"))) void hook_rx(frame_t *f){ hear(f,0); stock_rx(f); }
__attribute__((used,section(".h.rx2"))) void hook_rx2(frame_t *f){ hear(f,1); stock_rx2(f); }

/* once per main loop turn */
__attribute__((used,section(".h.main"))) void hook_main(void){
  stock_events();
  uint8_t t=TICK50, last=S.last; S.last=t;
  if(t<last){                                      /* the counter went round: 100 ms passed */
    for(slot_t *s=S.slot;s<S.slot+SLOTS;s++){ LOCK; if(s->age<2559) s->age++; if(s->since<255) s->since++; UNLOCK; }
    LOCK; if(S.left){ S.left--; S.due=1; } UNLOCK; }
  if(READY!=1||TX_BUSY) return;                    /* never wait for the serial line */
  if(S.hello){ static const uint8_t h[3+15]={0x16,0x41,15,FORMAT,MINOR,BUILD>>8,BUILD&255,SLOTS,BUSES,0,0,'b','m','w','-','c','i','c'};
    S.hello=0; stock_send((uint8_t*)h); return; }
  if(!S.left||!S.due) return;
  S.due=0;
  uint8_t m[3+PAYLOAD], *p=m+4; int k=S.turn;      /* where the last frame was full, the next one goes on */
  for(int n=0;n<SLOTS;n++,k++){ if(k>=SLOTS) k=0; slot_t *s=&S.slot[k];
    if(k>=S.slots || !s->seen || s->since<(s->fresh?s->every:AGAIN)) continue;
    if(p+6+8>m+3+PAYLOAD) break;
    LOCK; uint32_t key=s->key; int len=s->len; p[4]=s->age/10; p[5]=len; for(int i=0;i<len;i++) p[6+i]=s->d[i]; s->fresh=0; s->since=0; UNLOCK;
    p[0]=key>>24; p[1]=key>>16; p[2]=key>>8; p[3]=key; p+=6+len; }
  S.turn=k;
  if(p==m+4) return;
  m[0]=0x16; m[1]=0x42; m[2]=p-m-3; m[3]=FORMAT; stock_send(m); }

static void listen(uint8_t *b,unsigned n){         /* b: the payload, n: its length */
  unsigned all=b[1], first=b[2];
  if(n<3 || (n-3)%7 || all>SLOTS || first+(n-3)/7>all) return;
  for(uint8_t *q=b+3;q<b+n;q+=7){ slot_t *s=&S.slot[first++]; uint32_t key=(uint32_t)q[0]<<24|q[1]<<16|q[2]<<8|q[3];
    LOCK; if(s->key!=key||s->mask!=q[5]||s->value!=q[6]){ s->key=key; s->mask=q[5]; s->value=q[6]; s->seen=s->fresh=0; s->since=255; }
    s->every=q[4]; UNLOCK; }
  /* slots beyond a shorter list are left as they are, but forget what they heard: it would be old when they are used again */
  LOCK; for(unsigned k=all;k<SLOTS;k++) S.slot[k].seen=0;
  S.slots=all; UNLOCK; }

__attribute__((used,section(".h.cmd"))) void hook_cmd(uint8_t *b,int n){
  if(n>=7 && n==b[4]+7 && b[n-1]==0xaf && (uint8_t)stock_xor(b,n-2)==b[n-2]){
    if(b[2]==0x16 && (b[3]==0xc0||b[3]==0xc1)){     /* ours, understood or not */
      if(b[4]<2||b[5]!=FORMAT) return;
      if(b[3]==0xc1) listen(b+5,b[4]);
      else if(b[4]==2){ LOCK; S.left=b[6]*10; UNLOCK; }
      return; }
    if(b[2]==0x13 && b[3]==0x59 && b[4]==2) S.hello=1; }
  stock_cmd(b,n); }
