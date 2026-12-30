# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""Export phone illustration and audit all plates. No network or nonstandard modules."""
from pathlib import Path
from math import sin, exp
import struct, zlib
import xml.etree.ElementTree as ET

white, amber, blue, grey = '#F3F1ED', '#FF922F', '#4DA3FF', '#A8A8AA'
out = ['''<svg xmlns="http://www.w3.org/2000/svg" width="390" height="844" viewBox="0 0 390 844" font-family="Roboto,system-ui,sans-serif" style="font-variant-numeric:tabular-nums">
<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<defs>
<linearGradient id="fill" x2="0" y2="1"><stop stop-color="#5e3511"/><stop offset="1" stop-color="#151517"/></linearGradient>
<g id="plot"><rect x="16" y="10" width="358" height="92" rx="8" fill="#151517"/><path stroke="#27272a" d="M16 56.5h358"/></g>
<path id="cursor" stroke="#f3f1ed" stroke-width="1.5" d="M211.75 10v92"/>
<g id="reticle" stroke="#404045"><circle r="56" fill="#151517" stroke="none"/><circle r="28" fill="none"/><path d="M-56 0h112M0 -56v112"/></g>
</defs>
<style>.state{display:none}.state:target{display:inline}#loading:target~.data,#partial:target~.complete{display:none}</style>
<rect width="390" height="844"/>''']
put = out.append
def text(x,y,s,size,weight=400,color=white,anchor='start'):
    put(f'<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" fill="{color}" text-anchor="{anchor}">{s}</text>')

def v(j,u):
    speed = 0 if u<.04 else max(0,.16+.24*abs(sin(17*u))+(.36*sin((u-.35)/.35*3.14) if .35<u<.7 else 0)-max(0,u-.95)*8)
    return (speed,min(1,.15+1.26*abs(sin(31*u))*speed),speed*abs(sin(23*u)),.25+.6*(1-exp(-5*u)),.32+.42*(1-exp(-9*u)))[j]

text(16,44,'‹ Drives',16,500,amber)
text(16,82,'Today, 17:58',26,700)
text(16,106,'44 min, 31.4 km, 4.1 L',15,400,grey)
put('<g id="loading" class="state">')
for i in range(4):
    put(f'<rect x="16" y="{150+i*128}" width="358" height="92" rx="8" fill="#151517"/>')
text(195,201,'Fetching the drive',17,500,white,'middle')
put('</g><g id="partial" class="state"><path stroke="#ec3a2e" stroke-width="3" d="M97.5 797v36"/>')
text(108,810,'The unit is off. Only part of this',14)
text(108,829,'drive was fetched.',14)
put('</g><g class="data complete">')
text(374,822,'Fetched. Works without the unit.',14,400,grey,'end')
put('</g><g class="data">')
colors = [amber,white,amber,blue,white]
for i,(name,value) in enumerate(zip(['Speed','Engine','Power (est.)','Oil and coolant'],['84 km/h','4,120 rpm','212 hp','101 / 92 °C'])):
    put(f'<g transform="translate(0 {140+i*128})"><use href="#plot"/>')
    text(16,0,name,14,400,grey)
    text(374,0,value,16,700,white,'end')
    traces = [3,4] if i==3 else [i]
    for j in traces:
        pts=' '.join(f'{20+350*n/90:.1f},{96-80*v(j,n/90):.1f}' for n in range(91))
        fill='none' if j else 'url(#fill)'
        put(f'<polyline fill="{fill}" stroke="{colors[j]}" stroke-width="2.2" stroke-linejoin="round" points="{pts}"/>')
    put('<use href="#cursor"/>')
    for j in traces:
        put(f'<circle cx="211.75" cy="{96-80*v(j,.546):.1f}" r="3.4" stroke="#151517" stroke-width="1.2" fill="{colors[j]}"/>')
    put('</g>')
put('<use href="#reticle" x="86" y="726"/><circle id="point" cx="104" cy="709" r="7" fill="#ff922f"/>')
text(164,700,'0.38 g',24,700)
text(164,722,'speeding up, turning right',14,400,grey)
put('<rect x="164" y="742" width="210" height="40" rx="8" fill="#ff922f"/>')
text(269,768,'Save to phone',16,700,'#111','middle')
text(16,822,'18:09:32',15,700)
put('</g><g id="delete" class="state"><rect width="390" height="844" opacity=".78"/><rect x="24" y="356" width="342" height="132" rx="14" fill="#1c1d21"/><rect x="46" y="385" width="4" height="69" rx="2" fill="#ec3a2e"/>')
text(65,412,'Delete all drives?',22,700)
text(65,443,'This cannot be undone.',16,400,'#c5c4c3')
put('</g></svg>')
svg=Path('phone/replay.svg')
svg.write_text('\n'.join(out)+'\n')
ET.parse(svg)
assert svg.stat().st_size<20000
print('Phone SVG',svg.stat().st_size)

runtime=0
for directory, count, size in [('panel',12,(384,480)),('screens',10,(1280,480)),('phone',4,(390,844)),('icons',14,None),('.',1,(960,570))]:
    files=sorted(Path(directory).glob('*.png'))
    assert len(files)==count, files
    for file in files:
        data=file.read_bytes()
        if data[37:41]!=b'sRGB':
            chunk=b'sRGB\0'
            data=data[:33]+struct.pack('>I',1)+chunk+struct.pack('>I',zlib.crc32(chunk))+data[33:]
            file.write_bytes(data)
        width,height,depth,typ=struct.unpack('>IIBB',data[16:26])
        assert depth==8 and len(data)<100000, file
        if size:
            assert (width,height)==size and typ==(6 if file.stem.endswith("-still") else 2), file
        else:
            assert width==height==int(file.stem.split('-')[-1]) and typ==6,file
        if file.stem.endswith('-still') or (directory=='icons' and width<512):
            runtime+=len(data)
    print(directory,count,'passed')
assert runtime<400000
assert len({p.read_bytes() for p in Path('panel').glob('*-still.png')})==1
print('Runtime PNGs including all six copies',runtime)
