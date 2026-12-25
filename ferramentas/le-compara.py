import re,glob,os,sys,statistics as st
B=os.path.expanduser("~/.cache/vodka-motor/med/"); d={}
for f in sorted(glob.glob(B+os.environ.get("PREFIXO","c")+"-*/log")):
    m,v=f.split("/")[-2].split("-")[1:]
    if not os.path.exists(os.path.dirname(f)+"/ok"): continue
    for l in open(f,errors="replace"):
        k=re.search(r"([0-9.]+) fps, ([0-9.]+) ms/frame \(([0-9.]+) ms prep.*?([0-9.]+) draws/frame",l)
        if k and float(k[4])>3500 and float(k[1])<100: d.setdefault(m,[]).append((float(k[4])/1000,float(k[2]),float(k[3]),v))
        k=re.search(r"kept_mb=(\d+) kept_in",l); c=re.search(r" card_mb=(\d+)",l)
        if k and c: d.setdefault(m+"|mem",[]).append(int(c[1])-int(k[1]))
al=[(m,)+x for m in d if "|" not in m for x in d[m]]
# inclinação comum de ms por mil objetos, com a média de cada modo tirada
num=den=0
for m in d:
    if "|" in m: continue
    x=[a[0] for a in d[m]]; y=[a[1] for a in d[m]]; mx,my=st.mean(x),st.mean(y)
    num+=sum((a-mx)*(b-my) for a,b in zip(x,y)); den+=sum((a-mx)**2 for a in x)
k=num/den; print("ms por mil objetos %.2f"%k)
for m in ("sem","pag","raios","tudo","leve","geo","bloco","ambos"):
    if m not in d: continue
    r=[y-k*(x-7) for x,y,_,_ in d[m]]; e=st.stdev(r)/len(r)**.5 if len(r)>1 else 0
    print("%-6s n=%2d  a 7 mil objetos: %.1f ms +-%.1f = %.1f FPS; preparo %.1f; VRAM sem cache %d; voltas %s"%(m,len(r),st.mean(r),e,1000/st.mean(r),st.mean(z[2] for z in d[m]),max(d.get(m+"|mem",[0])),{v:round(st.mean([y-k*(x-7) for x,y,_,w in d[m] if w==v]),1) for v in sorted({z[3] for z in d[m]})}))
