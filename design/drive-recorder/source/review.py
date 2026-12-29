# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Yoni Gozman
"""Lossless review PDF. Embed opaque PNG scanlines without resampling."""
import sys
from pathlib import Path
import struct

objects=[None,None,b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>']
def obj(data):
    objects.append(data)
    return len(objects)
def stream(desc,data):
    return obj(f'<< {desc} /Length {len(data)} >>\nstream\n'.encode()+data+b'\nendstream')
def image(path):
    data=Path(path+'.png').read_bytes()
    w,h,d,t=struct.unpack('>IIBB',data[16:26])
    assert d==8 and t==2
    i=8
    pixels=b''
    while i<len(data):
        n=int.from_bytes(data[i:i+4],'big')
        if data[i+4:i+8]==b'IDAT':pixels+=data[i+8:i+8+n]
        i+=n+12
    return stream(f'/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /Columns {w} /BitsPerComponent 8 >>',pixels),w,h
pages=[]
def sheet(title,items,columns):
    cols=columns
    cell=960/cols
    rows=len(items)//cols
    resources=[]
    cmds=[]
    for i,(name,path) in enumerate(items):
        ref,w,h=image(path)
        factor=(cell-12)/w
        rh=factor*h+32
        x=24+cell*(i%cols)
        y=18+rh*(rows-1-i//cols)
        resources.append(f'/X{i} {ref} 0 R')
        cmds.append(f'0.83 0.84 0.86 rg BT /F 12 Tf {x} {y+h*factor+8} Td ({name}) Tj ET q {w*factor} 0 0 {h*factor} {x} {y} cm /X{i} Do Q')
    top=rows*rh+65
    head=f'0.105 0.113 0.13 rg 0 0 996 {top} re f 1 1 1 rg BT /F 21 Tf 24 {top-36} Td ({title}) Tj ET 1 .60 .22 rg BT /F 12 Tf 725 {top-35} Td (OpenP2000    /    Classic instrument    /    {len(pages)+1:02}) Tj ET '
    content=stream('',(head+' '.join(cmds)).encode())
    pages.append(obj(f'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 996 {top}] /Resources << /Font << /F 3 0 R >> /XObject << {" ".join(resources)} >> >> /Contents {content} 0 R >>'.encode()))
sheet('Timers panel',[(i.title().replace('-',' '),'panel/'+i) for i in ('ready','timing','best','result','not-counted','no-car-data')],3)
for page in ('drives','one-drive','timers'):
    sheet(page.replace('-',' ').capitalize(),[('Night','screens/'+page),('Day','screens/'+page+'-day')],1)
sheet('Empty states',[('Drives','screens/drives-empty'),('Timers','screens/timers-empty')],1)
sheet('Summary only',[('Drives','screens/drives-summary'),('One drive','screens/one-drive-summary')],1)
sheet('Phone replay',[(i.title(),'phone/'+i) for i in ('replay','loading','partial','delete')],4)
sheet('Visual reference',[('Palette, spacing and instruments','style')],1)
objects[0]=b'<< /Type /Catalog /Pages 2 0 R >>'
objects[1]=f'<< /Type /Pages /Count {len(pages)} /Kids [{" ".join(str(i)+" 0 R" for i in pages)}] >>'.encode()
pdf=bytearray(b'%PDF-1.4\n%\xe2\xe3\xcf\xd3\n')
xref=f'xref\n0 {len(objects)+1}\n0000000000 65535 f \n'
for i,b in enumerate(objects,1):
    xref+=f'{len(pdf):010} 00000 n \n'
    pdf+=f'{i} 0 obj\n'.encode()+b+b'\nendobj\n'
pdf+=(xref+f'trailer\n<< /Size {len(objects)+1} /Root 1 0 R >>\nstartxref\n{len(pdf)}\n%%EOF').encode()
Path(sys.argv[1]).write_bytes(pdf)
