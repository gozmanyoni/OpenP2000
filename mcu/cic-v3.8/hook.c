/* SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (C) 2026 Yoni Gozman
 *
 * Car data for the P2000, BMW CIC v3.8 (build 03): listens to K-CAN frames the stock MCU application
 * already receives and, only after Linux asks, reports a summary over the existing serial link.
 * Nothing is ever added to or changed on the car's bus. Own code and data only; the stock
 * functions are called at their v3.8 addresses.
 *
 * Linux -> MCU  16/C0 [n]   n = 0 off, 1..50 = report every n x 100 ms; expires after 30 s unless repeated
 * Linux -> MCU  16/C1 [2n]  the messages to pass on, n = 0..16, big-endian words: bits 0-10 id, bit 15 set for one from the
 *                           CIC's side, bit 14 set for only those whose first byte ends in bits 11-13 (a list in parts).
 *                           Kept until another list comes; a word that stays in its place keeps what was heard.
 * MCU -> Linux  16/41 [4]   once after each 13/59 (Linux says it is ready): version 1, features (bit 0 car data, bit 2 16/C1),
 *                           the values this application can report (the seen bits of 16/40), 0
 * MCU -> Linux  16/42 [12]  one message passed on, only while 16/40 is on: version 2, its word (2), its age in s (255 = that or
 *                           more), its bytes (8, FF where it has none). Soon after it changed, and besides each again in turn, one a second.
 * MCU -> Linux  16/40 [20]  version 1, seen bits (2), rpm x4 (2), torque raw (2), pedal raw(1), coolant+48,
 *                           oil+48, speed x10 (2), battery raw (2), fuel l, outside x2+80, range x16 (2), gear raw,
 *                           (numbers big-endian). A value not seen for 3 s has its bit cleared and reads 0;
 *                           battery 12 s, fuel and range 25 s: a real E90 M3 sends them every 5 and 10 s only. */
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
#define SLOTS 16
enum { RPM, TORQUE, TEMP, SPEED, BATT, FUEL, OUTSIDE, GEAR, N };
typedef struct { uint8_t d[N][8]; volatile uint8_t age[N]; uint8_t period, wait, last, hello; uint16_t left;
  struct { volatile uint16_t cfg, age; volatile uint8_t seen, fresh, d[8]; } slot[SLOTS]; uint8_t rwait, again, turn[2]; } state_t;
#define S (*(state_t*)0x20004000)                  /* above the stock stack top 0x20003ff8 */

__attribute__((used,section(".h.init"))) void hook_init(void){
  uint32_t *p=(uint32_t*)&S; for(unsigned i=0;i<(sizeof(state_t)+3)/4;i++) ((volatile uint32_t*)p)[i]=0;
  stock_init(); }

/* in the CAN interrupts; each side has its own words, so the two never write the same slot */
static __attribute__((noinline)) void relay(frame_t *f,uint32_t side){
  if(f->ide||f->rtr||!f->dlc) return;
  for(int k=0;k<SLOTS;k++){ uint32_t c=S.slot[k].cfg;
    if(!c || (c&0x87ff)!=(side|f->id) || ((c>>14&1) && (f->d[0]&15)!=(c>>11&7))) continue;
    for(int i=0;i<8;i++){ uint8_t v=i<f->dlc?f->d[i]:0xff; if(S.slot[k].d[i]!=v){ S.slot[k].d[i]=v; S.slot[k].fresh=1; } }
    if(!S.slot[k].seen) S.slot[k].seen=S.slot[k].fresh=1;
    S.slot[k].age=0; } }

/* in the CAN interrupt, before the stock handler */
__attribute__((used,section(".h.rx"))) void hook_rx(frame_t *f){
  int k=-1;
  if(S.period && !f->ide && !f->rtr) switch(f->id){
    case 0x0aa: k=RPM; break;     case 0x0a8: k=TORQUE; break; case 0x1d0: k=TEMP; break;
    case 0x1a0: k=SPEED; break;   case 0x3b4: k=BATT; break;   case 0x330: k=FUEL; break;
    case 0x2ca: k=OUTSIDE; break; case 0x1d2: k=GEAR; break; }
  if(k>=0){ static const uint8_t need[N]={6,3,2,2,2,8,1,1}, life[N]={30,30,30,30,120,250,30,30}; if(f->dlc>=need[k]){ for(int i=0;i<8;i++) S.d[k][i]=f->d[i]; S.age[k]=life[k]; } }
  relay(f,0); stock_rx(f); }
__attribute__((used,section(".h.rx2"))) void hook_rx2(frame_t *f){ relay(f,0x8000); stock_rx2(f); }

/* the next one that changed, or, once a second, the next one that was heard; 0: none */
static int pass_on(int only_fresh){
  for(int n=0;n<SLOTS;n++){ int k=(S.turn[only_fresh]+n)%SLOTS; if(!(only_fresh?S.slot[k].fresh:S.slot[k].seen)) continue;
    uint8_t m[3+12]; m[0]=0x16; m[1]=0x42; m[2]=12; m[3]=2; __asm__ volatile("cpsid i":::"memory");
    uint32_t c=S.slot[k].cfg, a=S.slot[k].age/10; m[4]=c>>8; m[5]=c; m[6]=a; for(int i=0;i<8;i++) m[7+i]=S.slot[k].d[i];
    S.slot[k].fresh=0; __asm__ volatile("cpsie i":::"memory");
    S.turn[only_fresh]=k+1; S.rwait=0; if(!only_fresh) S.again=0; stock_send(m); return 1; }
  return 0; }

/* once per main loop turn */
__attribute__((used,section(".h.main"))) void hook_main(void){
  stock_events();
  if(S.hello && READY==1 && !TX_BUSY){ static const uint8_t h[3+4]={0x16,0x41,4,1,5,(1<<N)-1,0}; S.hello=0; stock_send((uint8_t*)h); return; }
  uint8_t t=TICK50; if(t>=S.last){ S.last=t; return; } S.last=t;      /* counter wrapped: 100 ms passed */
  for(int i=0;i<SLOTS;i++){ __asm__ volatile("cpsid i":::"memory"); if(S.slot[i].age<2559) S.slot[i].age++; __asm__ volatile("cpsie i":::"memory"); }
  if(!S.period) return;
  S.wait++; if(S.rwait<255) S.rwait++; if(S.again<255) S.again++;
  for(int i=0;i<N;i++) if(S.age[i]) S.age[i]--;
  if(!--S.left){ S.period=0; return; }
  /* these go in a turn 16/40 leaves free; with none free 16/40 gives way 0.3 s after the last one, at most every other turn */
  if((S.wait<S.period||S.rwait>=3) && READY==1 && !TX_BUSY && ((S.again>=10 && pass_on(0)) || pass_on(1))){ if(S.wait>=S.period) S.wait--; return; }
  if(S.wait<S.period) return;
  if(READY!=1||TX_BUSY){ S.wait--; return; }                          /* never wait for the serial line */
  S.wait=0;
  uint8_t d[N][8], seen=0; 
  for(int k=0;k<N;k++){ __asm__ volatile("cpsid i":::"memory"); int ok=S.age[k]!=0; for(int i=0;i<8;i++) d[k][i]=ok?S.d[k][i]:0; __asm__ volatile("cpsie i":::"memory"); if(ok) seen|=1<<k; }
  uint8_t m[3+20]={0x16,0x40,20,1,0,seen, d[RPM][5],d[RPM][4], d[TORQUE][2],d[TORQUE][1], d[RPM][3], d[TEMP][0],d[TEMP][1],
    d[SPEED][1]&15,d[SPEED][0], d[BATT][1]&15,d[BATT][0], d[FUEL][3], d[OUTSIDE][0], d[FUEL][7],d[FUEL][6], d[GEAR][0],0};
  stock_send(m); }

__attribute__((used,section(".h.cmd"))) void hook_cmd(uint8_t *b,int n){
  if(n>=7&&b[2]==0x16&&b[3]==0xc1&&b[4]<=2*SLOTS&&!(b[4]&1)&&n==b[4]+7&&b[n-1]==0xaf&&(uint8_t)stock_xor(b,n-2)==b[n-2]){
    for(int k=0;k<SLOTS;k++){ uint32_t c=2*k<b[4]?b[5+2*k]<<8|b[6+2*k]:0; if(S.slot[k].cfg==c) continue;
      __asm__ volatile("cpsid i":::"memory"); S.slot[k].cfg=c; S.slot[k].seen=S.slot[k].fresh=0; __asm__ volatile("cpsie i":::"memory"); }
    return; }
  if(n==8&&b[2]==0x16&&b[3]==0xc0&&b[4]==1&&b[7]==0xaf&&(uint8_t)stock_xor(b,6)==b[6]){
    uint8_t p=b[5]; if(p>50) return; if(p&&!S.period){ S.wait=0; for(int i=0;i<N;i++) S.age[i]=0; } S.left=300; S.period=p; return; }
  if(n==9&&b[2]==0x13&&b[3]==0x59&&b[8]==0xaf&&(uint8_t)stock_xor(b,7)==b[7]) S.hello=1;
  stock_cmd(b,n); }
