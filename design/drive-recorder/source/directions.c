// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Yoni Gozman
// Offline illustration. Render with render.sh and a Roboto variable TTF.
#include <cairo-ft.h>
#include <stdio.h>
#include <math.h>
#include <stdlib.h>
static cairo_t *c;
static cairo_font_face_t *face;
enum { W=0xf3f1ed, U=0xc5c4c3, S=0xa8a8aa, A=0xff922f, P=0xff9a3c,
       BG=0x080a0e, L=0x303234, M=0x36393e };
#define rgb(k) (((k)>>16)&255)/255.,(((k)>>8)&255)/255.,((k)&255)/255.
void color(int k){cairo_set_source_rgb(c,rgb(k));}
void box(double x,double y,double w,double h,int k){
    color(k); cairo_rectangle(c,x,y,w,h); cairo_fill(c);
}
void stroke(double x,double y,double a,double b,double w,int k){
    color(k);cairo_move_to(c,x,y);cairo_line_to(c,a,b);
    cairo_set_line_width(c,w);cairo_stroke(c);
}
void circle(double x,double y,double r,int k){
    color(k);cairo_arc(c,x,y,r,0,2*M_PI);cairo_fill(c);
}
void gradient(double x,double y,double a,double b,int *colors,int n){
    cairo_pattern_t *p=cairo_pattern_create_linear(x,y,a,b);
    for(int i=0;i<n;i++) cairo_pattern_add_color_stop_rgb(p,i/(n-1.),rgb(colors[i]));
    cairo_set_source(c,p);cairo_pattern_destroy(p);
}
#define grad(x,y,a,b,...) gradient(x,y,a,b,(int[]){__VA_ARGS__},sizeof((int[]){__VA_ARGS__})/sizeof(int))
#define silver 0x515157,0xfafafa,0x909094,0xeaeaec,0x737377,0xbebebe,0x424247
void metal(double r,int reverse){
    double a=reverse?-r:r;
    grad(-a,-a*.65,a,a*.65,silver);
    cairo_arc(c,0,0,r,0,2*M_PI);cairo_fill(c);
}
double label(double x,double y,const char *s,int size,int weight,int k,int right){
    cairo_font_options_t *o=cairo_font_options_create();
    cairo_font_options_set_variations(o,weight==700?"wght=700":weight==500?"wght=500":"wght=400");
    cairo_font_options_set_hint_metrics(o,CAIRO_HINT_METRICS_OFF);
    cairo_font_options_set_hint_style(o,CAIRO_HINT_STYLE_NONE);
    cairo_set_font_options(c,o);cairo_font_options_destroy(o);
    cairo_set_font_face(c,face);cairo_set_font_size(c,size);
    cairo_text_extents_t e;cairo_text_extents(c,s,&e);
    color(k);cairo_move_to(c,x-right*e.x_advance,y);cairo_show_text(c,s);cairo_new_path(c);
    return x+e.x_advance;
}
void button(double angle,double w,double length){
    cairo_save(c);cairo_rotate(c,angle);
    grad(-w/2,0,w/2,0,silver);
    cairo_rectangle(c,-w*.29,-length+3,w*.58,length-33);cairo_fill(c);
    cairo_rectangle(c,-w*.5,-length,w,5);cairo_fill(c);
    stroke(-w*.47,-length,w*.47,-length,1,0xe7e7e7);
    cairo_restore(c);
}
void watch(double x,double y,double scale,int light){
    cairo_save(c);cairo_translate(c,x,y+4*scale);cairo_scale(c,scale,scale*.96);
    button(0,17,51);button(.78,13,46);button(-.78,13,46);
    circle(0,3,39,0x3c3d41);
    cairo_save(c);cairo_translate(c,0,2);metal(39,1);cairo_restore(c);
    circle(0,0,39,0xdedee1);metal(38.2,0);metal(34,1);
    circle(0,0,32,0x111215);
    grad(-16,-29,10,29,light?0xf9f9f8:0x36373b,light?0xbababd:0x0b0b0e);
    cairo_arc(c,0,0,30.8,0,2*M_PI);cairo_fill(c);
    for(int i=0;i<60;i++){
        cairo_save(c);cairo_rotate(c,i*M_PI/30);
        stroke(0,-28,0,i%5?-25.6:-21,i%5?.82:2.3,light?0x222329:0xeeeeee);
        cairo_restore(c);
    }
    if(!light){
        cairo_set_line_width(c,4);color(P);cairo_arc(c,0,0,18,-M_PI/2,-.64);cairo_stroke(c);
    }
    cairo_rotate(c,light?1.05:.93);
    color(light?0x582907:0x151619);
    stroke(1,8,1,-24,4,light?0x794019:0x0b0b0b);
    stroke(0,8,0,-25,3.5,0xff911e);
    circle(0,0,5,0x333438);metal(4,0);circle(0,0,1.7,0x333438);
    cairo_restore(c);
}
void small(int i,int y){
    if(i==2){watch(47,y,.46,0);return;}
    cairo_save(c);cairo_translate(c,47,y);
    if(i==0){
        for(int j=0;j<3;j++){
            int x=-20+abs(j-1)*5;
            grad(x,0,4,0,0x66666b,0xf6f6f6,0x94949b);
            cairo_rectangle(c,x,j*7-9,5-x,4);cairo_fill(c);
        }
        grad(0,-14,0,14,0xffcb79,P,0xd45f05);
        cairo_move_to(c,2,-14);cairo_line_to(c,21,0);cairo_line_to(c,2,14);
        cairo_line_to(c,6,0);cairo_fill(c);
    }else{
        cairo_rotate(c,.21);
        grad(-15,0,-11,0,0x57575a,0xffffff,0x77777b);
        cairo_rectangle(c,-15,-17,4,37);cairo_fill(c);
        for(int a=0;a<5;a++)for(int b=0;b<3;b++){
            double x=-11+a*6,y=-17+b*6;
            grad(x,y,x+6,y+6,((a+b)%2)?0x45464a:0xfefefe,((a+b)%2)?0x101115:0x929295);
            cairo_rectangle(c,x,y,6,6);cairo_fill(c);
        }
        box(-11,1,30,3,P);
    }
    cairo_restore(c);
}
void panel(int b){
    box(0,0,384,480,BG);
    label(24,42,"Timers",26,500,W,0);
    for(int i=0;i<4;i++)box(273+i*23,30,i==3?18:10,5,i==3?P:0x777a82);
    box(24,62,336,1,M);
    label(24,102,"0-100 km/h",25,500,P,0);
    if(b)box(295,69,65,27,P);
    label(b?348:360,b?90:96,"Best",20,700,b?BG:P,1);
    double end=label(b?24:55,193,"4.5",96,700,b?P:W,0);
    label(end+9,192,"s",27,500,U,0);
    watch(312,148,1,b);
    for(int i=0;i<36;i++){
        double x=round(24+i*(b?9.34:9.4));
        if(!b)box(x,217,7,10,P);
        else {
            color(P);cairo_move_to(c,x+3,215);cairo_rel_line_to(c,6,0);
            cairo_rel_line_to(c,-3,14);cairo_rel_line_to(c,-6,0);cairo_fill(c);
        }
    }
    for(int i=0;i<3;i++){
        int y=246+78*i;
        box(24,y,336,1,M);
        if(!b)small(i,y+39);
        label(b?24:81,y+47,(char*[]){"100-200","1/4 mile","Before"}[i],23,500,U,0);
        label(336,y+51,(char*[]){"11.8","12.7","4.6"}[i],41,700,W,1);
        label(345,y+51,"s",22,500,U,0);
    }
}
double speed(double u){
    return u<.04?0:fmax(0,.16+.24*fabs(sin(u*17))+
        (u>.35&&u<.7?.36*sin((u-.35)/.35*3.14):0)-(u>.95?(u-.95)*8:0));
}
void trace(){
    for(int i=0;i<=200;i++){
        double t=i/200.;
        cairo_line_to(c,46+1188*t,305-140*speed(t));
    }
}
void drive(int b){
    box(0,0,1280,480,0);
    circle(38,24,13,A);circle(38,24,9,0);
    label(68,33,"OpenP2000",25,400,S,0);label(1252,33,"18:42",24,500,W,1);
    stroke(59,79,50,88,2.5,A);stroke(50,88,59,97,2.5,A);
    label(85,99,"Today, 17:58",31,500,W,0);box(19,114,1242,1,L);
    label(46,150,"Speed",20,400,S,0);label(1234,150,"km/h",20,400,S,1);
    if(!b){
        trace();cairo_line_to(c,1234,305);cairo_line_to(c,46,305);
        grad(0,180,0,305,0x5e3511,0x100803);cairo_fill(c);
    }
    for(int i=0;i<3;i++)box(46,165+70*i,1188,1,L);
    if(b)for(int i=0;i<=72;i++)box(46+round(16.5*i),305,1,i%6?4:9,i%6?L:0x66676a);
    cairo_set_line_join(c,CAIRO_LINE_JOIN_ROUND);
    trace();color(b?U:A);cairo_set_line_width(c,3);cairo_stroke(c);
    double y=305-140*speed(655./1188);
    if(b){
        cairo_save(c);cairo_rectangle(c,46,160,655,150);cairo_clip(c);
        trace();color(A);cairo_stroke(c);cairo_restore(c);
        box(630,126,142,38,W);label(648,154,"84 km/h",27,700,0,0);
    }else label(716,190,"84 km/h",26,700,W,0);
    box(700,160,2,150,W);circle(701,y,9,0);circle(701,y,7,W);circle(701,y,3,b?0:A);
    label(46,338,"17:58",18,400,S,0);label(1234,338,"18:42",18,400,S,1);
    if(b){
        grad(0,354,0,480,0x16181c,0x050608);cairo_rectangle(c,19,354,1242,126);cairo_fill(c);
        box(19,354,1242,1,L);
    }
    for(int i=0;i<6;i++){
        int x=46+i*209;
        if(i)box(x-26,373,1,68,L);
        label(x,391,((char*[]){"Time","Distance","Fuel","Highest oil","Peak power est.","Peak G"})[i],20,400,S,0);
        double end=label(x,438,((char*[]){"44","31.4","4.1","104","388","0.71"})[i],b?46:41,700,W,0);
        label(end+7,438,((char*[]){"min","km","L","°C","hp","g"})[i],20,500,U,0);
    }
}
int main(int argc,char **argv){
    FT_Library lib;FT_Face ft;
    if(argc!=2||FT_Init_FreeType(&lib)||FT_New_Face(lib,argv[1],0,&ft))return 1;
    face=cairo_ft_font_face_create_for_ft_face(ft,0);
    for(int i=0;i<4;i++){
        int w=i%2?1280:384;
        cairo_surface_t *s=cairo_image_surface_create(CAIRO_FORMAT_RGB24,w,480);
        c=cairo_create(s);
        if(i%2)drive(i/2);else panel(i/2);
        char path[90];sprintf(path,"directions/%c/%s.png",'a'+i/2,i%2?"one-drive":"panel-best");
        if(w==384){
            cairo_surface_flush(s);
            unsigned char *buf=cairo_image_surface_get_data(s);
            for(int j=0;j<w*480;j++)for(int channel=0;channel<3;channel++)
                if(buf[4*j+channel]<5)return 3;
        }
        if(cairo_status(c)||cairo_surface_write_to_png(s,path))return 2;
        cairo_destroy(c);cairo_surface_destroy(s);
    }
    return 0;
}
