# acha-flicadas.py PASTA SAIDA.png: em quadros seguidos, acha blocos que mudam por 1 a 4 quadros e voltam ao que eram.
import sys,glob,re
from PIL import Image
from concurrent.futures import ProcessPoolExecutor
W,H=64,36
def le(p): return Image.open(p).convert("L").resize((W,H),Image.BOX).tobytes()
def main():
    f=sorted((int(re.search(r"frame-(\d+)\.png",p)[1]),p) for p in glob.glob(sys.argv[1]+"/frame-*.png"))
    with ProcessPoolExecutor(8) as e: a=list(e.map(le,[p for _,p in f],chunksize=8))
    ev=[]; seg=sum(f[i][0]+1==f[i+1][0] for i in range(len(f)-1))
    for i in range(1,len(f)):
        melhor=0
        for d in range(1,5):
            j=i-1+d+1                       # quadros i..j-1 diferentes, i-1 e j iguais
            if j>=len(f) or f[j][0]-f[i-1][0]!=d+1: break
            x,y=a[i-1],a[j]; n=0
            for k in range(W*H):
                b=x[k]
                if abs(b-y[k])<=3 and all(abs(a[m][k]-b)>=12 for m in range(i,j)): n+=1
            melhor=max(melhor,n)
        if melhor>=3: ev.append((melhor,i))
    print(f"{len(f)} fotos, {seg} pares seguidos; {len(ev)} flicadas; blocos por flicada (de {W*H}): {sorted((n for n,_ in ev),reverse=True)[:10]}; quadros {[f[i][0] for _,i in ev][:12]}")
    if ev:
        t=sorted(ev,reverse=True)[:3]; m=Image.new("RGB",(3*640,360*len(t)))
        for r,(_,i) in enumerate(t):
            for c in range(3): m.paste(Image.open(f[min(i-1+c,len(f)-1)][1]).convert("RGB").resize((640,360)),(640*c,360*r))
        m.save(sys.argv[2])
if __name__=="__main__": main()
