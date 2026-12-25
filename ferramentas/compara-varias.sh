#!/bin/bash
# compara-varias.sh "NOME [VAR=valor ...]" ...: mesma versão (em rt/, já preparada), uma abertura da cena fixa por item.
# Mostra FPS, CPU por quadro, tradução por quadro, custo por bind, RAM e VRAM. Repita um item para ver a variação normal.
D="$(cd "$(dirname "$0")" && pwd)"; T=$HOME/.cache/vodka-motor; i=0
soma(){ cat /proc/$1/task/*/stat 2>/dev/null | python3 -I -c '
import sys
a=l=0
for s in sys.stdin:
    n=s[s.index("(")+1:s.rindex(")")]; f=s[s.rindex(")")+2:].split(); t=int(f[11])+int(f[12]); a+=t; l+=t*n.startswith("larp-list")
print(a,l)'; }
for c in "$@"; do
  set -- $c; n=$1; shift; i=$((i+1)); N=v-$i-$n; pgrep -f "vodka\.exe run" >/dev/null && { echo OCUPADO; exit 1; }
  bash "$D/mede.sh" $N 76 VODKA_DENTRO=1 "$@" > $T/x.txt 2>&1 & C=$!
  sleep 50; P=$(for p in $(pgrep -f "vodka\.exe run.*--execute"); do echo "$(ls /proc/$p/task | wc -l) $p"; done | sort -n | tail -1 | cut -d' ' -f2)
  a=($(soma $P)); q0=$(date +%s.%N); sleep 20; b=($(soma $P)); q1=$(date +%s.%N)
  R=$(awk '/^VmRSS|^RssAnon/{printf "%s %.0f MB ",$1,$2/1024}' /proc/$P/status); V=$(nvidia-smi --query-compute-apps=pid,used_memory --format=csv,noheader,nounits 2>/dev/null | awk -F, -v p=$P '$1==p{print $2}')
  [ -n "$V" ] || V=$(nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits)
  wait $C; f=$(ls -t $T/med/$N/*.png 2>/dev/null | head -1); [ -n "$f" ] && mv "$f" $T/med/$N/cena.foto; rm -f $T/med/$N/*.png
  python3 -I - $T/med/$N/log ${a[0]:-0} ${a[1]:-0} ${b[0]:-0} ${b[1]:-0} $q0 $q1 $N "$R VRAM $V MB $(grep -o 'queda=.*' $T/x.txt)" <<'PY'
import sys,re,datetime as d
f,a,l,b,m,q0,q1,N,q=sys.argv[1:]; a,l,b,m=map(int,(a,l,b,m)); q0,q1=float(q0),float(q1); v=[]; w=[]
for s in open(f,errors="replace"):
    h=re.search(r"20\d\d-\S+?Z",s)
    if not h: continue
    t=d.datetime.fromisoformat(h[0].replace("Z","+00:00")).timestamp()
    if not q0<=t<=q1+4: continue
    k=re.search(r"([0-9.]+) fps, ([0-9.]+) ms/frame.*?([0-9.]+) draws/frame",s)
    if k: v.append(tuple(map(float,k.groups())))
    k=re.search(r"traducao ([0-9.]+) ms;.*?bind ([0-9.]+) ms \((\d+)\).*?com cache (\d+), acertos (\d+)",s)
    if k: w.append(tuple(map(float,k.groups())))
if not v: print(N,"SEM QUADROS",q); sys.exit()
n=len(v); fps=sum(x[0] for x in v)/n; Q=fps*(q1-q0); s=""
if w:
    c=len(w); x=[sum(z[i] for z in w)/c for i in range(5)]; s=f"; traducao {x[0]:.1f} ms de relogio, {1000*x[1]/x[2]:.2f} us por bind, estagios {x[4]:.0f}/{x[3]:.0f} acertos"
print(f"{N}: {fps:.1f} FPS, {sum(x[2] for x in v)/n:.0f} desenhos; CPU por quadro {10*(b-a)/Q:.1f} ms, traducao {10*(m-l)/Q:.1f} ms{s} | {q}",flush=True)
PY
done; echo FIM
