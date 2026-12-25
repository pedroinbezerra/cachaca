#!/bin/bash
# compara-exe.sh A.exe B.exe [ORDEM]: abre a cena fixa com cada versão (padrão: a b b a), preparando pelo lançador
# a cada troca, e mostra FPS e CPU por quadro (processo inteiro e threads de tradução). Resultados em med/x-*.
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; A=$1; B=$2; i=0
cpu(){ cat /proc/$1/task/*/stat 2>/dev/null | python3 -I -c '
import sys
a=l=0
for s in sys.stdin:
    n=s[s.index("(")+1:s.rindex(")")]; f=s[s.rindex(")")+2:].split(); t=int(f[11])+int(f[12]); a+=t; l+=t*n.startswith("larp-list")
print(a,l)'; }
for m in ${3:-a b b a}; do
  i=$((i+1)); N=x-$m-$i; pgrep -f "vodka\.exe run|bin/lancador" >/dev/null && { echo OCUPADO; exit 1; }
  [ $m = a ] && E=$A || E=$B; cp -p "$E" $T/rt/vodka.exe; timeout 200 bash "$D/bateria.sh" 0 | head -1 || exit 1
  bash "$D/mede.sh" $N 80 > $T/x.txt 2>&1 & C=$!
  sleep 54; P=$(for p in $(pgrep -f "vodka\.exe run.*--execute"); do echo "$(ls /proc/$p/task | wc -l) $p"; done | sort -n | tail -1 | cut -d' ' -f2)
  a=($(cpu $P)); q0=$(date +%s.%N); sleep 20; b=($(cpu $P)); q1=$(date +%s.%N); wait $C; rm -f $T/med/$N/*.png
  python3 -I - $T/med/$N/log ${a[0]:-0} ${a[1]:-0} ${b[0]:-0} ${b[1]:-0} $q0 $q1 $N "$(grep -o 'queda=.*' $T/x.txt)" <<'PY'
import sys,re,datetime as d
f,a,l,b,m,q0,q1,N,q=sys.argv[1:]; a,l,b,m=map(int,(a,l,b,m)); q0,q1=float(q0),float(q1); v=[]
for s in open(f,errors="replace"):
    k=re.search(r"([0-9.]+) fps, ([0-9.]+) ms/frame \(([0-9.]+) ms prep.*?([0-9.]+) draws/frame",s)
    if k:
        t=d.datetime.fromisoformat(re.search(r"20\d\d-\S+?Z",s)[0].replace("Z","+00:00")).timestamp()
        if q0<=t<=q1+1: v.append(tuple(map(float,k.groups())))
if not v: print(N,"SEM QUADROS",q); sys.exit()
n=len(v); fps=sum(x[0] for x in v)/n; Q=fps*(q1-q0)
print(f"{N}: {fps:.1f} FPS, {sum(x[1] for x in v)/n:.2f} ms, {sum(x[3] for x in v)/n:.0f} desenhos; CPU por quadro {10*(b-a)/Q:.1f} ms, traducao {10*(m-l)/Q:.1f} ms; {q}")
PY
done; echo FIM
