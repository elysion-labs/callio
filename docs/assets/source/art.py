# Makes the icons, the art of the media controls and the banners from the character.
# python docs/assets/source/art.py docs/assets/source/mascot.png apps/callio docs/assets
# Needs Pillow and the fonts of Windows.
import sys, math, os
from PIL import Image, ImageDraw, ImageFilter, ImageFont
cut,app,docs=sys.argv[1:4]
L=Image.LANCZOS
me=Image.open(cut).convert('RGBA')
def grad(w,h,a,b):
    g=Image.new('RGB',(64,64)); p=g.load()
    for y in range(64):
        for x in range(64):
            t=(x+y)/126; p[x,y]=tuple(round(a[i]+(b[i]-a[i])*t) for i in range(3))
    return g.resize((w,h),Image.BICUBIC).convert('RGBA')
def glow(im,cx,cy,r,c,al):
    s=8; m=Image.new('L',(im.width//s,im.height//s)); ImageDraw.Draw(m).ellipse([(cx-r)/s,(cy-r)/s,(cx+r)/s,(cy+r)/s],fill=al)
    m=m.filter(ImageFilter.GaussianBlur(r/s/2)).resize(im.size,Image.BICUBIC)
    im.alpha_composite(Image.merge('RGBA',[Image.new('L',im.size,v) for v in c]+[m]))
def put(im,s,x,y):
    c=me.resize((round(me.width*s),round(me.height*s)),L); t=Image.new('RGBA',im.size); t.paste(c,(round(x),round(y))); im.alpha_composite(t)
A,B=(24,92,66),(6,28,20)
def back(n):
    return Image.new('RGBA',(n,n),(0,0,0,255))
# full bleed icon: the head large, the shoulders run off the lower edge
ic=back(1024); put(ic,.98,1024/2-627*.98+0,-10+20); 
rm=Image.new('L',(4096,4096)); ImageDraw.Draw(rm).rounded_rectangle([0,0,4095,4095],radius=920,fill=255)
ri=ic.copy(); ri.putalpha(rm.resize((1024,1024),L)); ri.save(f'{app}/icon/icon.png',optimize=True)
fg=Image.new('RGBA',(1024,1024)); s=.6; put(fg,s,512-615*s,512-490*s); fg.save(f'{app}/icon/android-foreground.png',optimize=True)
lum=fg.convert('L'); m=Image.composite(lum.point(lambda v:max(0,min(255,(v-90)*2))),Image.new('L',fg.size),fg.getchannel('A'))
al=Image.new('L',fg.size); al.paste(m); 
from PIL import ImageChops
al=ImageChops.multiply(al,fg.getchannel('A'))
Image.merge('RGBA',[Image.new('L',fg.size,255)]*3+[al]).resize((432,432),L).save(f'{app}/icon/android-monochrome.png',optimize=True)
ic.convert('RGB').resize((512,512),L).save(f'{app}/android/res/drawable-nodpi/callio_art.png',optimize=True)
me.crop((40,20,1200,1220)).resize((580,600),L).save(f'{docs}/mascot.webp',quality=90,method=6)
# GitHub drops styles, so the round corners are part of the picture.
def rounded(im,r):
    m=Image.new('L',(im.width*4,im.height*4)); ImageDraw.Draw(m).rounded_rectangle([0,0,m.width-1,m.height-1],radius=r*4,fill=255)
    im=im.convert('RGBA'); im.putalpha(m.resize(im.size,L)); return im
def banner(dark,out):
    W,H=2560,1280
    im=Image.new('RGBA',(W,H),(0,0,0,255) if dark else (226,229,235,255))
    d=ImageDraw.Draw(im,'RGBA')
    ink=(255,255,255) if dark else (17,18,20); soft=(165,172,168) if dark else (88,92,100)
    mint=(110,231,171) if dark else (34,160,104)
    lay=Image.new('RGBA',(W,H)); l=ImageDraw.Draw(lay)
    for k,(amp,al,ph) in enumerate([(46,150,0),(30,70,1.3)]):
        pts=[]
        for x in range(0,W+8,8):
            e=math.exp(-((x-520)/520)**2)+.12
            pts.append((x,1070+amp*e*math.sin(x/58+ph)*math.sin(x/190+ph)))
        l.line(pts,fill=mint+(al,),width=7-2*k,joint='curve')
    im.alpha_composite(lay)
    def bubble(x,y,w,h,bars,left):
        f=(30,33,32,255) if dark else (255,255,255,255); o=(62,68,65,255) if dark else (206,210,218,255)
        t=Image.new('RGBA',(W,H)); q=ImageDraw.Draw(t)
        tx=x+w*.24 if left else x+w*.76
        q.polygon([(tx-24,y+h-6),(tx+24,y+h-6),(tx-(26 if left else -26),y+h+36)],fill=f)
        q.rounded_rectangle([x,y,x+w,y+h],radius=h//2.4,fill=f,outline=o,width=3)
        n=len(bars); g=w/(n+2)
        for i,b in enumerate(bars):
            cx=x+g*(i+1.5); q.rounded_rectangle([cx-7,y+h/2-b,cx+7,y+h/2+b],radius=7,fill=mint)
        im.alpha_composite(t)
    F='C:/Windows/Fonts/'
    big=ImageFont.truetype(F+'segoeuib.ttf',300); cn=ImageFont.truetype(F+'msyhbd.ttc',72); sm=ImageFont.truetype(F+'msyh.ttc',44)
    d.text((170,330),'Callio',font=big,fill=ink)
    d.text((190,712),'和朋友开口就聊',font=cn,fill=ink)
    d.text((192,832),'自建服务器的轻量语音聊天',font=sm,fill=soft)
    bubble(1130,250,250,120,[14,30,44,24,36,16],False)
    bubble(1190,880,200,104,[12,28,38,22],False)
    put(im,1.06,1290,40)
    rounded(im.convert('RGB').resize((1600,800),L),32).save(out,quality=88,method=6)
banner(True,f'{docs}/banner-dark.webp'); banner(False,f'{docs}/banner-light.webp')
