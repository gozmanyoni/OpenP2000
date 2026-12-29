// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Yoni Gozman
// Offline plates only. Reuse the approved direction's drawing primitives.
#define main preview_main
#include "directions.c"
#undef main

#include <string.h>
#include <assert.h>
static cairo_surface_t *surface;
void begin(int w,int h){
    surface=cairo_image_surface_create(CAIRO_FORMAT_ARGB32,w,h);
    c=cairo_create(surface);
}
void save(const char *path){
    cairo_surface_flush(surface);
    if(strncmp(path,"panel/",6)==0){
        unsigned char *p=cairo_image_surface_get_data(surface);
        for(int i=0;i<384*480;i++)for(int k=0;k<3;k++)assert(p[4*i+k]>=5);
    }
    assert(!cairo_status(c));
    if(cairo_surface_write_to_png(surface,path))exit(2);
    cairo_destroy(c);cairo_surface_destroy(surface);
}
void centered(int x,int y,const char *s,int sz,int wt,int ink){
    cairo_save(c);cairo_rectangle(c,0,0,0,0);cairo_clip(c);
    double w=label(0,0,s,sz,wt,ink,0);cairo_restore(c);
    label(x-w/2,y,s,sz,wt,ink,0);
}
void ring(double x,double y,double r,double width,int ink){
    color(ink);cairo_set_line_width(c,width);cairo_arc(c,x,y,r,0,2*M_PI);cairo_stroke(c);
}
void roundbox(double x,double y,double w,double h,double r,int ink){
    color(ink);
    cairo_arc(c,x+w-r,y+r,r,-M_PI/2,0);
    cairo_arc(c,x+w-r,y+h-r,r,0,M_PI/2);
    cairo_arc(c,x+r,y+h-r,r,M_PI/2,M_PI);
    cairo_arc(c,x+r,y+r,r,M_PI,3*M_PI/2);cairo_fill(c);
}
const char *names[]={"stopwatch","rolling-start","quarter-mile","best-run","standing-start","road","g-force"};
// Directional brushing and a narrow machined bevel on exported metal.
// Keep a straight-alpha edge when Cairo serialises the surface.
void brush(int size){
    cairo_surface_flush(surface);
    unsigned *px=(unsigned*)cairo_image_surface_get_data(surface);
    for(int y=1;y<size-1;y++)for(int x=1;x<size-1;x++){
        int i=y*size+x;
        unsigned v=px[i];
        if((v>>24)!=255)continue;
        int r=v>>16&255,g=v>>8&255,b=v&255;
        int depth=size/128+1;
        int hi=y>=depth&&x>=depth&&(px[i-depth*size-depth]>>24)<180;
        int lo=y<size-depth&&x<size-depth&&(px[i+depth*size+depth]>>24)<180;
        int delta=hi?28:lo?-36:0;
        if(abs(r-b)<12&&r>72&&size==512){
            delta+=((y*137+y*y*13)%17)-8;
            r=r/4*4;g=g/4*4;b=b/4*4;
        }
        int rr=fmin(255,fmax(5,r+delta)),gg=fmin(255,fmax(5,g+delta)),bb=fmin(255,fmax(5,b+delta));
        px[i]=0xff000000u|(rr<<16)|(gg<<8)|bb;
    }
    cairo_surface_mark_dirty(surface);
}
void icon(int n,double x,double y,double size){
    cairo_save(c);cairo_translate(c,x,y);cairo_scale(c,size/46,size/46);
    if(n==0) watch(0,0,46./96,0);
    if(n==1||n==2){cairo_translate(c,-47,0);small(n-1,0);}
    if(n==3){
        // Polished dial with split marker
        cairo_scale(c,1,.95);circle(0,1,20,0x555559);metal(20,0);metal(18,1);
        circle(0,0,16,0x17181c);
        for(int i=-4;i<=4;i++){
            cairo_save(c);cairo_rotate(c,i*.55);
            stroke(0,-14,0,-11,1.7,W);cairo_restore(c);
        }
        cairo_rotate(c,.8);stroke(0,-15,0,4,3,P);metal(3,0);
    }
    if(n==4){
        grad(-19,0,-12,0,silver);cairo_rectangle(c,-19,-17,7,34);cairo_fill(c);
        grad(-9,-8,-9,8,0x74757a,0xffffff,0x86878a);
        cairo_rectangle(c,-9,-3,18,6);cairo_fill(c);
        grad(0,-14,0,14,0xffcb79,P,0xd45f05);
        cairo_move_to(c,3,-14);cairo_line_to(c,21,0);cairo_line_to(c,3,14);
        cairo_line_to(c,7,0);cairo_fill(c);
    }
    if(n==5){
        for(int i=-1;i<=1;i+=2){
            grad(4*i,-17,20*i,18,silver);
            cairo_move_to(c,3*i,-17);cairo_line_to(c,6*i,-17);
            cairo_line_to(c,21*i,18);cairo_line_to(c,12*i,18);cairo_fill(c);
        }
        box(-1,-17,2,6,P);box(-1.5,-7,3,8,P);box(-2,6,4,12,P);
    }
    if(n==6){
        cairo_scale(c,1,.94);metal(21,0);metal(19,1);circle(0,0,17,0x17181b);
        ring(0,0,9,1.5,0x8c8d90);stroke(0,-17,0,17,1.3,U);stroke(-17,0,17,0,1.3,U);
        circle(6,-6,5,0x462405);circle(6,-6,4.2,P);
    }
    cairo_restore(c);
}
const char *states[]={"ready","timing","best","result","not-counted","no-car-data"};
void gauge(int state,int still){
    begin(384,480);
    if(still){
        cairo_set_source_rgba(c,8./255,10./255,14./255,237./255);cairo_paint(c);
    }else box(0,0,384,480,BG);
    label(24,42,"Timers",26,500,W,0);
    for(int i=0;i<4;i++)box(273+i*23,30,i==3?18:10,5,i==3?P:0x777a82);
    box(24,62,336,1,M);
    icon(0,312,148,96);
    for(int i=0;i<36;i++)box(round(24+9.4*i),217,7,10,0x535457);
    for(int i=0;i<3;i++){
        int y=246+78*i;
        box(24,y,336,1,M);icon(i+1,47,y+39,46);
    }
    if(!still){
        const char *note[]={"Ready","","Best","","Not counted","No car data"};
        label(24,102,"0-100 km/h",25,500,P,0);
        label(360,96,note[state],20,state==2?700:500,state==2?P:U,1);
        if(state==1) label(24,193,"Timing",60,700,W,0);
        else if(state==2||state==3){
            double end=label(55,193,state==2?"4.5":"4.7",96,700,W,0);
            label(end+9,192,"s",27,500,U,0);
            for(int i=0;i<(state==2?36:34);i++)box(round(24+9.4*i),217,7,10,P);
        }else label(24,193,"--",96,700,W,0);
        for(int i=0;i<3;i++){
            int y=246+i*78;
            label(81,y+47,i==0?"100-200":i==1?"1/4 mile":state==2?"Before":"Best 0-100",23,500,U,0);
            int blank=state==5||((state==1||state==4)&&i<2);
            const char *value=i==0?"11.8":i==1?(state==2?"12.7":"12.9"):(state==3?"4.5":"4.6");
            label(336,y+51,blank?"--":value,41,700,W,1);
            if(!blank)label(345,y+51,"s",22,500,U,0);
        }
    }
    char file[120];sprintf(file,"panel/%s%s.png",states[state],still?"-still":"");save(file);
}
int bg,ink,dim,unit,accent,line,off;
void theme(int day){
    bg=day?0xecebea:0;ink=day?0x111111:W;dim=day?0x505154:S;
    unit=day?0x363639:U;accent=day?0xae441d:A;line=day?0xbababb:L;off=day?0x77787b:0x535457;
}
void header(int page){
    box(0,0,1280,480,bg);
    circle(38,24,13,accent);circle(38,24,9,bg);
    label(68,33,"OpenP2000",25,400,dim,0);label(1252,33,"18:42",24,500,ink,1);
    stroke(59,79,50,88,2.5,accent);stroke(50,88,59,97,2.5,accent);
    label(85,99,page==0?"Drives":page==1?"Today, 17:58":"Timers",31,500,ink,0);
    box(19,114,page==1?1242:581,1,line);
}
void rows(int timers,int empty){
    const char *dates[]={"Today, 17:58","Today, 08:12","Yesterday, 21:30","Sun 27 Dec, 10:05","Sat 26 Dec, 17:40","Sat 26 Dec, 13:02"};
    const char *dist[]={"31.4 km","18.9 km","64.0 km","142 km","9.2 km","9.4 km"};
    const char *timer[]={"0-100 km/h","100-200 km/h","80-120 km/h","0-60 mph","Quarter mile"};
    const char *best[]={"4.5 s","11.8 s","2.6 s","4.3 s","12.7 s"};
    for(int i=0;i<(timers?5:6);i++){
        int y=125+i*58;
        if(!i){
            grad(19,0,600,0,bg?0xe4bc9f:0x5e3511,bg);
            cairo_rectangle(c,19,y,581,58);cairo_fill(c);box(19,y+2,5,54,accent);
        }
        label(46,y+38,timers?timer[i]:dates[i],26,i?500:700,ink,0);
        label(560,y+38,timers?(empty&&!i?"--":best[i]):dist[i],23,400,i?dim:ink,1);
        stroke(584,y+22,591,y+29,2,ink);stroke(591,y+29,584,y+36,2,ink);
        box(46,y+57,554,1,line);
    }
}
void stats(int full){
    const char *keys[]={"Time","Distance","Fuel","Highest oil","Peak power est.",full?"Peak G":"Average"};
    const char *values[]={"44","31.4","4.1","104","388",full?"0.71":"43"};
    const char *units[]={"min","km","L","°C","hp",full?"g":"km/h"};
    for(int i=0;i<6;i++){
        int x=full?46+209*i:664+194*(i%3),y=full?391:300+95*(i/3);
        if(full&&i)box(x-26,373,1,68,line);
        label(x,y,keys[i],20,400,dim,0);
        double end=label(x,y+(full?47:44),values[i],full?41:40,700,ink,0);
        label(end+7,y+(full?47:44),units[i],20,500,unit,0);
    }
}
void plot(int full){
    cairo_save(c);
    if(!full){cairo_translate(c,664,125);cairo_scale(c,560./1188,120./140);cairo_translate(c,-46,-165);}
    trace();cairo_line_to(c,1234,305);cairo_line_to(c,46,305);
    grad(0,180,0,305,bg?0xe1b79e:0x5e3511,bg?bg:0x100803);cairo_fill(c);
    if(full){for(int i=0;i<3;i++)box(46,165+70*i,1188,1,line);}
    trace();cairo_restore(c);color(accent);cairo_set_line_width(c,3);
    cairo_set_line_join(c,CAIRO_LINE_JOIN_ROUND);cairo_stroke(c);
    if(!full){box(664,250,560,1,line);return;}
    label(46,150,"Speed",20,400,dim,0);label(1234,150,"km/h",20,400,dim,1);
    double y=305-140*speed(655./1188);
    label(716,190,"84 km/h",26,700,ink,0);
    box(700,160,2,150,ink);circle(701,y,9,bg);circle(701,y,7,ink);circle(701,y,3,accent);
    label(46,338,"17:58",18,400,dim,0);label(1234,338,"18:42",18,400,dim,1);
}
void history(int empty){
    label(664,99,"0-100 km/h",26,500,accent,0);
    if(empty){label(664,204,"Not timed yet",30,500,unit,0);return;}
    double x=label(664,205,"4.5",110,700,ink,0);
    label(x+10,204,"s",30,500,unit,0);label(1224,204,"Best, 27 Dec",22,400,dim,1);
    const char *dates[]={"Today, 18:20","27 Dec, 10:31","27 Dec, 10:12","20 Dec, 16:44","20 Dec, 16:02"};
    const char *values[]={"4.7 s","4.5 s","4.6 s","4.8 s","5.1 s"};
    int widths[]={207,253,230,184,115};
    for(int i=0;i<5;i++){
        int y=262+42*i;
        label(664,y,dates[i],22,400,unit,0);
        box(850,y-14,widths[i],12,i==1?accent:off);
        label(1224,y,values[i],24,700,ink,1);
    }
}
void screen(int page,int day,int mode){
    begin(1280,480);theme(day);header(page);
    if(page==0&&mode==1)label(46,172,"No drives yet",30,500,unit,0);
    else{
        if(page!=1)rows(page==2,mode==1);
        if(page==2)history(mode==1);
        else{
            if(!page)label(664,99,"Today, 17:58",26,500,accent,0);
            if(mode==2)centered(page?640:944,page?234:195,"Only the summary was kept",26,500,unit);
            else plot(page);
            stats(page);
        }
    }
    char path[120];sprintf(path,"screens/%s%s.png",page==0?"drives":page==1?"one-drive":"timers",
        day?"-day":mode==1?"-empty":mode==2?"-summary":"");save(path);
}
// Phone illustrations. The plots are fixture data, never a library for the device.
double sample(int n,double u){
    if(n==0)return speed(u);
    if(n==1)return fmin(1,.15+1.26*fabs(sin(u*31))*speed(u));
    if(n==2)return speed(u)*fabs(sin(u*23));
    return n==3?.25+.60*(1-exp(-5*u)):.32+.42*(1-exp(-9*u));
}
void graph(int n,int width){
    int y=140+n*128,x=round(20+(width-40)*.546);
    const char *titles[]={"Speed","Engine","Power (est.)","Oil and coolant"};
    const char *values[]={"84 km/h","4,120 rpm","212 hp","101 / 92 °C"};
    label(16,y,titles[n],14,400,S,0);label(width-16,y,values[n],16,700,W,1);
    roundbox(16,y+10,width-32,92,8,0x151517);
    box(16,y+56,width-32,1,0x27272a);
    for(int j=n;j<=(n==3?4:n);j++){
        int k=j==1||j==4?W:j==3?0x4da3ff:A;
        for(int i=0;i<=90;i++){
            double u=i/90.;cairo_line_to(c,20+(width-40)*u,y+96-80*sample(j,u));
        }
        if(!n){
            cairo_path_t *p=cairo_copy_path(c);
            cairo_line_to(c,width-20,y+96);cairo_line_to(c,20,y+96);
            grad(0,y+22,0,y+96,0x5e3511,0x151517);cairo_fill(c);
            cairo_append_path(c,p);cairo_path_destroy(p);
        }
        color(k);cairo_set_line_width(c,2.2);cairo_set_line_join(c,CAIRO_LINE_JOIN_ROUND);cairo_stroke(c);
    }
    box(x,y+10,1.5,92,W);
    for(int j=n;j<=(n==3?4:n);j++){
        double h=y+96-80*sample(j,.546);
        circle(x+.75,h,4,0x151517);circle(x+.75,h,2.8,j==1||j==4?W:j==3?0x4da3ff:A);
    }
}
void phone(int state,int w){
    begin(w,844);box(0,0,w,844,0);
    label(16,44,"‹ Drives",16,500,A,0);
    label(16,82,"Today, 17:58",26,700,W,0);
    label(16,106,"44 min, 31.4 km, 4.1 L",15,400,S,0);
    int dx=(w-390)/2;
    // Measure with the same font and size used for the narrowest text slots.
    cairo_save(c);cairo_rectangle(c,0,0,0,0);cairo_clip(c);
    assert(label(164+dx,0,"speeding up, turning right",14,400,S,0)<=w-16);
    assert(label(108,0,"The unit is off. Only part of this",14,400,W,0)<=w-16);
    assert(label(16,0,"18:09:32",15,700,W,0)+12+label(0,0,"Fetched. Works without the unit.",14,400,S,0)<=w-16);
    cairo_restore(c);
    if(state==1){
        for(int i=0;i<4;i++)roundbox(16,150+128*i,w-32,92,8,0x151517);
        centered(w/2,201,"Fetching the drive",17,500,W);
    }else{
        for(int i=0;i<4;i++)graph(i,w);
        int x=86+dx,t=164+dx;
        circle(x,726,56,0x151517);ring(x,726,28,1,0x404045);
        box(x,670,1,112,0x404045);box(x-56,726,112,1,0x404045);
        circle(x+18,709,7,A);
        label(t,700,"0.38 g",24,700,W,0);label(t,722,"speeding up, turning right",14,400,S,0);
        roundbox(t,742,w-16-t,40,8,A);centered((w-16+t)/2,768,"Save to phone",16,700,0x111111);
        label(16,822,"18:09:32",15,700,W,0);
        if(state==2){
            box(96,797,3,36,0xec3a2e);
            label(108,810,"The unit is off. Only part of this",14,400,W,0);
            label(108,829,"drive was fetched.",14,400,W,0);
        }else label(w-16,822,"Fetched. Works without the unit.",14,400,S,1);
        if(state==3){
            cairo_set_source_rgba(c,0,0,0,.78);cairo_paint(c);
            roundbox(24,356,w-48,132,14,0x1c1d21);
            roundbox(46,385,4,69,2,0xec3a2e);
            label(65,412,"Delete all drives?",22,700,W,0);
            label(65,443,"This cannot be undone.",16,400,U,0);
        }
    }
    if(w==390)save(((const char*[]){"phone/replay.png","phone/loading.png","phone/partial.png","phone/delete.png"})[state]);
    else{
        // Check both ends without publishing extra states.
        assert(!cairo_status(c));cairo_destroy(c);cairo_surface_destroy(surface);
    }
}
void style(void){
    begin(960,570);cairo_scale(c,.75,.75);box(0,0,1280,760,BG);
    label(40,57,"Drive recorder",36,700,W,0);label(1240,55,"A   /   Classic instrument",25,500,P,1);
    box(40,82,1200,1,M);
    int swatches[]={0,BG,W,S,U,A,P,0x5e3511,0x535457,0xa7abb2,0xec3a2e,0x4da3ff,0xecebea,0x111111,0xae441d};
    const char *tags[]={"Screen","Panel 93%","Text","Secondary","Units","Focus","Panel live","Focus fade","Unlit","Lines 29%","Warning","Phone","Day","Day text","Day live"};
    for(int i=0;i<15;i++){
        int x=40+i%5*244,y=108+i/5*75;
        box(x,y,54,54,M);box(x+1,y+1,52,52,swatches[i]);
        char code[12];sprintf(code,"#%06X",swatches[i]);
        label(x+68,y+22,tags[i],20,500,W,0);label(x+68,y+48,code,18,400,S,0);
    }
    box(40,342,1200,1,M);
    label(40,390,"Roboto",26,500,W,0);label(460,390,"Spacing",26,500,W,0);
    label(856,390,"Rotary focus",26,500,W,0);
    label(40,484,"4.5",96,700,W,0);label(215,484,"11.8",41,700,W,0);
    label(40,527,"96 / 41   Bold panel digits",20,400,U,0);
    label(40,561,"31   Medium title",20,500,U,0);
    label(40,595,"20   Regular label",20,400,U,0);
    const char *notes[]={"Panel inset   24 px","Panel rows   78 px","List inset   19 px","List rows   58 px","Status bar   50 px","Phone inset   16 px"};
    for(int i=0;i<6;i++)label(460,430+i*33,notes[i],20,400,U,0);
    grad(856,0,1240,0,0x5e3511,0);cairo_rectangle(c,856,412,384,58);cairo_fill(c);
    box(856,414,5,54,A);label(883,450,"Today, 17:58",26,700,W,0);
    label(856,510,"5 px edge   /   54 px high",20,400,U,0);
    label(856,544,"96 ms maximum",20,400,U,0);
    label(856,578,"Cursor   2 px   /   18 px point",20,400,U,0);
    box(40,637,1200,1,M);
    for(int i=0;i<7;i++)icon(i,92+180*i,700,i?60:96);
    save("style.png");
}
int main(int argc,char **argv){
    FT_Library lib;FT_Face ft;
    if(argc!=2||FT_Init_FreeType(&lib)||FT_New_Face(lib,argv[1],0,&ft))return 1;
    face=cairo_ft_font_face_create_for_ft_face(ft,0);
    for(int i=0;i<6;i++){gauge(i,0);gauge(i,1);}
    for(int i=0;i<3;i++){screen(i,0,0);screen(i,1,0);}
    screen(0,0,1);screen(0,0,2);screen(1,0,2);screen(2,0,1);
    for(int i=0;i<4;i++){phone(i,360);phone(i,390);phone(i,430);}
    for(int i=0;i<7;i++)for(int k=0;k<2;k++){
        int size=k?512:i?46:96;begin(size,size);icon(i,size/2,size/2,size);
        brush(size);char path[100];sprintf(path,"icons/%s-%d.png",names[i],size);save(path);
    }
    style();return 0;
}
