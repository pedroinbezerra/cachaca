# Cachaça

**Um projeto de otimização** para rodar bem, no Linux, a **sua própria cópia** de um jogo de Xbox Series.

Não é um emulador. O processador do console é da mesma família do PC, então o código do jogo roda direto. Quem faz o jogo abrir é uma camada de compatibilidade, que parte do [vodka](https://github.com/skuza-oss/vodka): ela atende às funções do sistema do console e traduz os shaders. **O trabalho daqui está em cima disso:** trocar o caminho até a placa de vídeo, gastar menos memória e CPU, tirar engasgos e quedas e deixar tudo simples de usar.

A ideia não é buscar ganhos absurdos. É **deixar de perder desempenho por falta de otimização**, com os mesmos presets do console.

Hoje ele é feito para um jogo só, o GTA VI: parte das correções usa endereços do executável dele. O motor gráfico, a tradução de shaders e o lançador podem servir de base para outros.

**Este repositório não contém o jogo** nem ajuda a obtê-lo. Você precisa dos arquivos extraídos do seu console.

## O que foi feito

### Motor gráfico próprio em Vulkan
- O jogo inteiro desenha direto em Vulkan. Antes, cada comando virava DirectX 12 e o Proton o traduzia de novo.
- Memória, imagens, filas, cópias, ray tracing, pipelines e tela são nossos (`larp-vk` e `larp-d3d`). O Proton continua só para rodar o executável, que é de Windows.
- Os shaders são convertidos para o formato do Vulkan; os 30.987 do cache de teste passaram no validador oficial.
- Gerador de quadros próprio, opcional: cerca de 1 ms de placa e 36 MB em 1080p. Desligado, não usa nada.
- DLSS da NVIDIA como opção, com cinco níveis, ligado direto ao nosso Vulkan. Vem desligado; veja [DLSS](#dlss-opcional).
- Menos envios à placa por quadro: na cena de teste, de 45 a 48 para 34.

### Shaders sem engasgo
- Tudo é compilado antes, na janela do lançador, com o jogo fechado, inclusive as combinações vistas nas suas partidas.
- Cache próprio, que o driver não descarta: cerca de 295 MB, contra 7,1 GB do caminho antigo.
- Quando algo muda, só é recompilado o que ficou diferente. Se a preparação parar, ela retoma sozinha.

### Memória de vídeo
- O que a CPU escreve vai direto para a VRAM, com Resizable BAR.
- Cache de texturas proporcional à VRAM da placa e texturas compactadas em blocos menores.
- A geometria vai direto para a VRAM, no próprio endereço em que o jogo a pede, sem uma segunda cópia na RAM. O que esvazia volta para a placa.
- Ray tracing reservando só o que usa.
- Em placas com menos de 8 GB, as imagens de desenho dividem a mesma memória, como no console. Economiza cerca de 600 MB, mas pode mostrar manchas piscando.
- O lançador pode simular uma placa de 8 GB ou 6 GB, com todas as economias ligadas.

### CPU
- Cópias gravadas em Vulkan, em lote: 8 mil delas caíram de 2,0 a 2,9 ms para cerca de 0,5 ms no teste isolado.
- Prioridade para as threads que seguram o quadro, sem senha de administrador.
- Dados de objetos escritos direto no destino, sem cópia intermediária.
- Menos conferência repetida por objeto desenhado: o que não mudou não é lido de novo.
- Criação em massa de cópias dividida entre threads ao entrar no mundo.
- Cópias de memória com AVX2 e dados do jogo em páginas de 2 MB.
- Os vídeos que passam dentro do jogo ficam na RAM, onde o decodificador os relê sem esperar a placa.
- Medições de desenvolvimento só rodam no modo de desenvolvedor.

### Estabilidade
- Corrigida uma perda de dados do Proton ao trocar blocos de memória, a causa mais provável das quedas no carregamento.
- Corrigida uma disputa entre threads na abertura do jogo.
- A abertura não fica mais presa por tanto tempo quando o servidor da Steam não responde.
- Com o gerador de quadros, a fila do jogo não fica mais presa na placa esperando um sinal da CPU. É uma prevenção contra uma trava rara, ainda não confirmada (veja [Ainda em aberto](#ainda-em-aberto)).
- O pedido de páginas de 2 MB desiste quando a RAM está fragmentada. Antes insistia: 23.479 recusas e 137 s de trabalho do sistema em uma sessão de 55 minutos.
- As mensagens de erro do jogo e da preparação ficam guardadas em `~/.cache/vodka`, para investigar uma queda depois.
- Registro detalhado de engasgos, quedas e uso de memória.

### Simplicidade
- Lançador nativo em Rust, com cerca de 6 MB, no lugar da interface web: perfil Series S ou X, Jogar, Preparar shaders e poucas opções.
- Fora do código: FSR, XeSS, Reflex, nitidez, menus e atalhos antigos, e a integração antiga do DLSS, trocada por uma nossa, menor. São mais de 45 mil linhas a menos.
- Medidor MangoHud opcional, só carregado quando ligado (Shift direito + F12), e aviso quando o Resizable BAR está desligado.

## DLSS (opcional)

Por padrão, a imagem é ampliada pelo método do próprio jogo. No console, o Series S usa o FSR 4, que ainda não roda aqui. Em placas **NVIDIA RTX**, dá para trocar esse passo pelo DLSS.

1. Baixe `nvngx_dlss.dll` do [repositório oficial da NVIDIA](https://github.com/NVIDIA/DLSS), na pasta `lib/Windows_x86_64/rel`. Testamos a versão 310.9.16. O arquivo tem licença própria e não vem neste projeto.
2. Coloque em `~/.local/share/lancador/dlss/`.
3. Reabra o lançador e escolha o nível em **DLSS**. Vale na próxima vez que o jogo abrir.

Medido com saída em 1080p, uma vez por nível, em uma cena parada, com o gerador de quadros desligado:

| Nível | O jogo desenha em | Tempo da placa por quadro | VRAM total em uso |
|---|---|---|---|
| Desligado | 1280x720 | 20,0 ms | 9,3 GB |
| DLAA | 1920x1080 | 25,3 ms | 10,3 GB |
| Qualidade | 1280x720 | 19,8 ms | 9,6 GB |
| Equilibrado | 1120x624 | 19,2 ms | 9,3 GB |
| Desempenho | 960x544 | 18,6 ms | 9,2 GB |
| Ultra desempenho | 640x368 | 17,1 ms | 8,9 GB |

O ganho dos níveis menores é pequeno, porque boa parte do trabalho da placa não depende da resolução. O DLSS serve mais para mudar a imagem do que para ganhar FPS. Se algo faltar, o jogo segue com o método dele e o motivo vai para o registro. Desligado, nada do DLSS é carregado.

## Resultados

Medidos em um i5-12400F com RTX 5060 Ti de 16 GB, perfil Series S, no Ubuntu.

**Efeito de mudanças isoladas**

| Mudança | Antes | Depois |
|---|---|---|
| Cache de shaders ampliado, mesma cena | 37 FPS, 1% low 10 FPS | 41 FPS, 1% low 14 FPS |
| Dados da CPU direto na VRAM, mesma cena | 35,8 FPS | 39,0 FPS |
| Prioridade das threads, variação entre quadros | 4,1 ms | 3,4 ms |

**Do começo até aqui**, em sessões de jogo com quantidade de objetos parecida:

| Objetos por quadro | 1ª sessão medida (22/12) | Sessão de 37 min (23/12) |
|---|---|---|
| 3.500 a 5.500 | 36,5 FPS | 41,0 FPS |
| 5.500 a 8.000 | 27,4 FPS | 33,3 FPS |
| 8.000 ou mais (até 11.000 na segunda) | 23,1 FPS | 29,0 FPS |

Os lugares visitados não eram os mesmos, então essa segunda tabela mostra a tendência, não uma medida exata. A troca do DirectX pelo Vulkan, sozinha, deixou o FPS praticamente igual. O que ela trouxe foi o controle do caminho até a placa, que permitiu parte dos ganhos acima. Na sessão de 37 minutos não houve queda, e 7 dos 8 engasgos foram nos primeiros 40 segundos.

O que foi estudado, testado e descartado está em [Estudos, testes e técnicas](#estudos-testes-e-técnicas).

## Estudos, testes e técnicas

Esta parte conta como as decisões foram tomadas, inclusive o que não deu certo. Os números são de uma máquina só (a mesma dos resultados acima) e muitos vêm de poucas repetições: servem para escolher um caminho, não como promessa.

### Como medimos

- **Prova pequena primeiro.** Ideia grande vira um programa separado, fora do jogo. Só entra no motor se a prova mostrar que vale.
- **Mesma cena, lado a lado.** O jogo abre sozinho num save de teste, com e sem a mudança, alternando a ordem. Sessões de jogo diferentes só são comparadas entre trechos com quantidade parecida de objetos.
- **Mais do que FPS.** Contam também os quadros lentos, CPU por objeto, RAM, VRAM e erros da placa. Economizar um recurso com o mesmo FPS já é ganho.
- **Liga e desliga.** Cada técnica nova nasce com a própria chave. Se um defeito aparece, dá para desligar uma por vez. Quando ela é aprovada, a chave sai do código.
- **Teste do atraso.** Atrasamos uma etapa de propósito para ver se ela segura o quadro. Em cena pesada, 33 ms a mais de CPU na tradução, somando as threads, viraram 2,6 ms no quadro. Atrasar o envio em 4 ms não mudou quase nada.
- **Quem joga valida.** Fotos automáticas não pegam tudo. Manchas rápidas, faróis que não iluminavam o chão e luzes distantes piscando foram percebidos jogando.

### Como validamos

- **Resultado idêntico:** cópias, descompressão e leitura de tabelas são comparadas byte a byte com o caminho antigo.
- **Shaders:** os 30.987 do cache de teste passaram no validador oficial do Vulkan.
- **Testes automáticos:** na última versão, 1.551 passaram na parte gráfica e 15 na base Vulkan. Sete da parte gráfica falham, todas já conhecidas de versões anteriores.
- **Imagem:** fotos de quadros seguidos, com um programa que procura o que pisca.
- **Presets dos consoles:** lemos do próprio jogo as opções gráficas dos perfis Series S e Series X e comparamos com valores publicados por terceiros, não confirmados pela Rockstar. As 29 que deu para conferir são iguais. A diferença conhecida é a ampliação do Series S. O perfil Series X ainda não foi testado jogando.
- **Auditoria do código:** 214 pontos levantados e conferidos um a um. Em 26/12 eram 108 feitos, 48 feitos em parte, 11 escritos mas desligados e 47 não feitos. Depois dessa contagem, mais nove foram trabalhados.

### O que descobrimos

| Estudo | Resultado | O que fizemos |
|---|---|---|
| Gravar e ler a VRAM pela CPU | Grava a 10,9 GB/s, lê a cerca de 0,1 GB/s | A CPU grava direto na VRAM, e evitamos que ela leia de lá |
| DirectX 12 pelo Proton x Vulkan direto, 6.000 desenhos | 2,0 a 2,75 ms x 1,2 ms de CPU | Motor próprio em Vulkan |
| Shaders recompilados mesmo com cache | O driver da NVIDIA testado passava a depender de um dicionário interno e recusava o cache em outra execução | Cache próprio, sem essa dependência |
| Quedas ao carregar (causa mais provável) | Trocar blocos de memória no Proton perdia dados: 1.018 perdas no teste | Correção, com 0 perdas no mesmo teste |
| O que a CPU espera | Nas threads principais do jogo, cerca de 40% dos ciclos parados esperando a RAM, na cena de teste | Menos releitura e páginas de 2 MB |
| Recorte claro na tela ao usar o foco do personagem | Um shader gravava a máscara do foco (720p) nas posições da tela (1080p): ela saía ampliada e cortada | Corrigido no teste, no mesmo shader das luzes distantes. Falta validar jogando na rua |
| Quanto custa ampliar a imagem | 0,58 ms por quadro no método do jogo; cerca de 0,9 a 1,1 ms no DLSS, em teste isolado | DLSS entra pela imagem, não pelo FPS |
| Quem usa a CPU | Cerca de 83% do tempo das threads principais é código do próprio jogo | Foco em não atrapalhar essas threads |

### Técnicas que ficaram

| Técnica | Efeito medido |
|---|---|
| Geometria na VRAM, no endereço em que o jogo a procura | 580 MB a menos de RAM, FPS igual ou um pouco melhor |
| Objetos de cada quadro gravados direto na VRAM | 5% menos CPU nas threads principais |
| Dados do jogo em páginas de 2 MB | Espera por tradução de endereços de 8,1% para 4,8%, ao custo de até cerca de 100 MB de RAM |
| Cópias de memória com AVX2 | De 3,5 a 10 vezes mais rápidas em blocos de 5 a 200 bytes; empate nos grandes |
| Pedido de memória reaproveitando bloco do mesmo tamanho | De 11 para 2,1 µs, em teste isolado |
| Criação de cópias em paralelo ao entrar no mundo | Etapa de 127 para 88 ms, em uma abertura de cada |
| Aviso de fim junto das listas | De 45 a 48 para 34 envios por quadro |
| Cache de leitura do disco só a partir do segundo pedido | Limite de 512 para 128 MB de RAM; 10,7% de acerto jogando |
| Compilação guiada pelo uso real (PGO) | Cerca de 4% menos CPU na cena fixa; não confirmado em jogo livre |

A geometria mostra por que a prova no jogo importa. A primeira versão derrubou o FPS de 46 para 20: o jogo relia uma pequena parte dela todo quadro, e ler da VRAM é lento. Só essa parte, 29,5 MB de 1.059 MB, voltou para a RAM, e o FPS se recuperou.

### Testado e deixado de fora

| Técnica | Por que não ficou |
|---|---|
| Descomprimir na placa os arquivos zlib do jogo | Com 128 pedidos, 88 ms na placa contra 11,5 ms em uma thread da CPU. O formato é sequencial |
| Texturas de endereço fixo (esparsas) | Com o envio dos dados, 11,4 contra 11,7 ms, gastando de 0,7% a 46% mais VRAM |
| Enviar só o que mudou, comparando os dados | A cópia caiu de 28 para 17 MB, mas descobrir o que mudou custou mais: 0,6 ms a mais por quadro |
| A placa ler sozinha as tabelas do jogo | Economia máxima de cerca de 1,2 ms de CPU por quadro, 0,5% do total |
| Leitura antecipada e dados compactos por objeto | Nenhum ganho nas comparações |
| Reaproveitar as texturas do objeto anterior | Conferir custou o mesmo que procurar de novo |
| Instrução MOVDIR64B e gravação em linhas de 64 bytes | A cópia comum já chega ao limite do barramento |
| Opção não documentada do driver da NVIDIA | Empate no desempenho e cerca de 590 MB a mais de VRAM |

### Ainda em aberto

- **Imagens dividindo a mesma memória:** poupa cerca de 600 MB, mas pode piscar. Por isso só é usada em placas com menos de 8 GB.
- **Trava da placa:** duas sessões, em 26/12 e 28/12, terminaram com a placa parada, sem erro registrado pelo driver. Um teste de estresse fora do jogo (`larp-d3d/examples/estresse.rs`) não repetiu o problema. A suspeita atual é a espera do gerador de quadros, que foi mudada. Falta uma sessão longa para confirmar.
- **DLSS em jogo livre:** as fotos ficaram certas em todos os níveis parados, e em Qualidade e Ultra com a câmera girando. Uma sessão de 7 minutos em DLAA ficou perto de 30 FPS, o limite do perfil. Falta avaliar a imagem em movimento rápido.
- **FSR 4 do console:** nosso leitor entende o código dele, mas ele ainda não roda aqui. Só poderia poupar uma parte dos 0,58 ms do método atual.
- **Contador por cópia:** libera cada cópia só quando a placa termina de usá-la. Zerou uma etapa que passava de 4 ms nos casos lentos, mas a placa travou uma vez com ele ligado. Foi corrigido e continua desligado até ser validado de novo.
- **Oito threads de tradução em vez de seis:** quadros lentos um pouco melhores em três aberturas, com o mesmo FPS. Falta repetir.
- **Só estudados, sem teste aqui:** descriptor heap e comandos gerados pela placa.
- **Placas AMD e Intel.** Nenhum teste até agora.

### Erros de medição que já cometemos

- Programas esquecidos em segundo plano invalidaram sessões inteiras. Os testes agora limpam o que abriram.
- O próprio medidor criava quadros lentos: um relatório de memória segurava a tela por cerca de 25 ms. As medições passaram para o modo de desenvolvedor, desligado ao jogar.
- Dirigir por script não serve para comparar: trânsito e pedestres mudam a cada vez.

### Material consultado

Recomendações da NVIDIA, AMD e Intel para Vulkan, memória e CPU, a especificação do Vulkan, material da Epic sobre a Unreal Engine e o código aberto do vkd3d-proton e do dxil-spirv. As recomendações serviram de ponto de partida; a decisão veio dos testes daqui.

Boa parte das provas está em `sonda-vulkan`, `sonda-esparsa` e `larp-vk/examples`, e os roteiros em `ferramentas`. Os roteiros foram feitos para a nossa máquina: use como referência, porque dependem de pastas e saves locais.

## Partes

| Pasta | O que é |
|---|---|
| `lancador` | Lançador em Rust: perfil do console, Jogar, Preparar shaders, medidor, gerador de quadros e DLSS |
| `vodka` | Camada de compatibilidade, modificada a partir do [vodka](https://github.com/skuza-oss/vodka) |
| `larp-d3d` | As chamadas gráficas da camada, atendidas direto em Vulkan |
| `larp-vk` | Base Vulkan: memória, imagens, filas, gerador de quadros e DLSS |
| `diagnostico` | A chave única do modo de desenvolvedor |
| `dxil-spirv` | Conversor de shaders, referência ao [projeto original](https://github.com/HansKristian-Work/dxil-spirv) |
| `ferramentas` | Scripts de compilação e de medição |
| `sonda-vulkan`, `sonda-esparsa` | Provas pequenas usadas para decidir o caminho |

## Compilar

Precisa de Rust (as versões estão em `rust-toolchain.toml`), `cargo-xwin`, `clang-cl`/`lld-link`, `cmake`, DXC com assinatura (`dxc` no `PATH`) e, para jogar, `umu-launcher` com um Proton GE. O `cargo-xwin` baixa partes do SDK da Microsoft: leia e aceite a licença deles.

```bash
git clone --recurse-submodules https://github.com/pedroinbezerra/cachaca.git
```

```bash
cd cachaca && ferramentas/conversor.sh
```

```bash
cd vodka && XWIN_ACCEPT_LICENSE=1 RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+crt-static" cargo xwin build --release --target x86_64-pc-windows-msvc -p larp
```

```bash
cd lancador && cargo build --release
```

## Limites conhecidos

- Desenvolvido e testado só em Ubuntu com uma placa NVIDIA. Há caminhos para AMD e Intel, ainda sem teste.
- Numa placa de 16 GB, o jogo usou de 8,0 a 8,7 GB de VRAM na última sessão. Simulando 8 GB e 6 GB, uma cena calma de teste ficou em 6,0 e 5,8 GB, mas nenhuma placa desses tamanhos foi testada de verdade.
- Em lugares muito cheios o FPS ainda cai para perto de 25.
- Ainda há quedas ocasionais: a última, em 28/12, perdeu a placa de vídeo depois de 55 minutos de jogo. A causa ainda não está provada; depois dela entrou uma prevenção.
- Luzes pequenas e distantes podem piscar, e o foco do personagem pode deixar um recorte claro na tela. As duas correções mexem em um shader do jogo, então o arquivo delas não pode ser distribuído aqui. A ideia é levá-las para o nosso tradutor de shaders.

## Licença e origem

GPL-3.0-or-later, como o vodka; veja `LICENSE`. A pasta `vodka` parte do commit `da4549a766325faecbd58d7c0b830b1614d2b44b` (19/12/2026) e foi modificada a partir de 21/12/2026: motor Vulkan próprio, menos uso de memória, correções de queda, remoção de menus, FSR, XeSS, Reflex e nitidez, e DLSS refeito como opção. O histórico e os autores originais estão no repositório deles. `dxil-spirv` e os itens em `vodka/third-party` seguem as próprias licenças.
