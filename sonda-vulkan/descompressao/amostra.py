import struct,os,random,time,zlib,collections
d=os.path.expanduser("~/.cache/vodka/dstorage/"); b=open(d+"index.bin","rb").read(); n=(len(b)-48)//72; data=open(d+"data.bin","rb")
z=[i for i in range(n) if struct.unpack_from("<I",b,48+i*72+44)[0]==1]; random.seed(1)
import zlib
jobs=[];tot=0
for i in random.sample(z,20000):
    r=b[48+i*72:120+i*72]; off,=struct.unpack_from("<Q",r,24); s,=struct.unpack_from("<I",r,32); loc,pl,ln=struct.unpack_from("<QII",r,48)
    if ln>256<<10: continue
    data.seek(loc+56); path=data.read(pl).decode()
    with open(os.path.expanduser("~/Downloads/GTA/")+path[3:].replace("\\","/"),"rb") as f: f.seek(off); c=f.read(s)
    jobs.append((c,ln)); tot+=ln
    if len(jobs)==2048: break
with open("amostra.bin","wb") as f:
    f.write(struct.pack("<I",len(jobs)))
    for c,ln in jobs: f.write(struct.pack("<II",len(c),ln)); f.write(c)
todos=[struct.unpack_from("<I",b,48+i*72+60)[0] for i in z]
print(len(jobs),"pedidos",tot>>20,"MB prontos; pedidos ate 256 KB:",round(100*sum(x<=256<<10 for x in todos)/len(todos)),"%, em bytes",round(100*sum(x for x in todos if x<=256<<10)/sum(todos)),"%")
