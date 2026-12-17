# Atlas 0.7: protocolo de desempenho reproduzível

**Estado:** o script está pronto para uma sessão de laboratório. Só foi feito um smoke test de 128 entradas, não uma medição da meta. O smoke verificou que o executável-base Windows devolveu 126 arquivos, 3 diretórios contando a raiz e 32.768 bytes alocados em 1/4/10 threads. O executável terminou rápido demais para observar o pico de memória. Nenhuma árvore de 100 mil ou 1 milhão foi criada.

## 1. Preparar a comparação

- Use o mesmo Windows, CPU, RAM, SSD NTFS local, plano de energia, condições de fundo, Rust stable x64 MSVC e configuração de tela. Anote modelo do SSD e versão/build do Windows. Compare dois SHAs completos, por exemplo o commit final 0.6 como base e o commit final 0.7 como candidato. Registre `git rev-parse HEAD` e `rustc -Vv` em cada checkout; a versão coletada pelo script precisa ser a mesma usada no build.
- Compile separadamente em cada checkout: `cargo build --locked --release --bin bench --bin Atlas`. Não compartilhe a pasta de build. A planilha CSV registra o SHA-256 de cada `bench.exe`; preserve também o hash de `Atlas.exe`.
- Use PowerShell 7. Fora da pasta de código, gere as duas árvores sintéticas abaixo **somente em uma janela de laboratório**, em destinos novos. Não aponte para um volume real em uso. A geração não apaga nada e pode demorar; o script exige autorização explícita para as árvores grandes.

```powershell
./Atlas-0.7-benchmark.ps1 -Mode Generate -Fixture 'D:\Lab\atlas-perf-100k' -Entries 100000 -AllowLargeFixture
./Atlas-0.7-benchmark.ps1 -Mode Generate -Fixture 'D:\Lab\atlas-perf-1m' -Entries 1000000 -AllowLargeFixture
```

Cada árvore tem exatamente a quantidade anunciada de arquivos + subdiretórios, sem contar a raiz. A distribuição é fixa, inclui arquivos vazios, não tem links e usa uma pasta por grupo de 999 arquivos. O `manifest.json` fica fora da árvore pesquisada, declara contagem e total alocado obtido consultando o NTFS **depois de fechar** cada arquivo novo, e registra a convenção de contagem de diretórios do scanner. Mantenha o corpus imutável após gerar; compare os dois binários com o mesmo corpus e manifesto.

## 2. Medir leitura e memória

- Não misture aquecimento do **cache de arquivos do Windows** com reutilização do **cache do Atlas**. O benchmark de terminal mede o scanner, não o cache de reabertura do aplicativo. Na interface, mantenha cenários distintos: cache Atlas ausente/desativado, e reabertura da mesma raiz com uma cópia Atlas válida. Não apague nem sobrescreva as preferências reais. Use um perfil de teste dedicado. Registre primeira apresentação de cache e conclusão da releitura ao vivo separadamente.
- Em cada tamanho faça cinco execuções de cada versão na mesma máquina, por cenário. Alterne a ordem base/candidato e registre a ordem. Para o lote aquecido, pré-aqueça a árvore com uma leitura descartada, então execute `bench.exe <pasta> 1 4 10`. Use o wrapper abaixo para validar o total a cada trilha e registrar o CSV. **Não trate** as trilhas 4 e 10 do lote inicial como frias.
- Para o cenário frio, restaure o mesmo convidado descartável/pronto e desligado (ou reinicie um computador de laboratório autorizado) antes de **cada** amostra, sem enumerar/abrir a árvore nem despertar antivírus/indexação manualmente. Execute só uma das trilhas 1/4/10 por restauro e repita cinco vezes por versão e trilha. Rotule `guest-first-read` ou `after-reboot-first-read`; não afirme que o cache físico do SSD ou do hipervisor foi esvaziado. O script não altera o cache, configurações de segurança, serviços ou estado de energia.
- O CSV separa tempo interno de scanner e tempo de processo (que inclui início e mais trilhas no lote). A memória de `1 4 10` é do processo inteiro, não uma medição por quantidade de threads. Use também o modo de trilha única para atribuir pico por cenário, mantendo a mesma preparação quente/fria. Se `PeakKind` não for `final-OS-peak`, não use a amostra como prova do limiar de memória: o valor pode ser inferior ao pico real ou indisponível. Obtenha o pico do processo com um coletor aprovado no laboratório e anote método/intervalo sem misturar medidas.

```powershell
# Um lote quente, por versão e repetição; preencha os caminhos, SHA e modelo.
./Atlas-0.7-benchmark.ps1 -Mode Measure -Fixture 'D:\Lab\atlas-perf-100k' `
  -Bench 'C:\Lab\base\target\release\bench.exe' -Commit $BaseSha `
  -OutputCsv 'D:\Lab\atlas-medicoes.csv' -DiskModel $ModeloSsd `
  -Condition OS-warm -Threads 1,4,10 -Run 1 -AllowLargeFixture

# Uma única trilha fria, por restauração independente.
./Atlas-0.7-benchmark.ps1 -Mode Measure -Fixture 'D:\Lab\atlas-perf-100k' `
  -Bench 'C:\Lab\candidato\target\release\bench.exe' -Commit $CandidatoSha `
  -OutputCsv 'D:\Lab\atlas-medicoes.csv' -DiskModel $ModeloSsd `
  -Condition guest-first-read -Threads 4 -Run 1 -AllowLargeFixture
```

O script rejeita resultados com erros, entradas ignoradas, contagens incorretas ou total alocado divergente. A árvore de desempenho não contém permissões especiais, links ou junções; cubra invariantes e cancelamento separadamente em fixtures pequenas.

## 3. Medir a interface, não apenas o scanner

- Para cada tamanho e versão, grave 5 sequências por cenário com resolução/DPI/escala/tema iguais, usando gravação/cronometria do laboratório com uma base de tempo comum. Marque `t0` no comando que confirma a raiz (não na abertura do programa) e `t1` no primeiro quadro com um retângulo do mapa correspondente a bytes medidos; spinner/tela vazia não conta. Anote taxa de quadros e resolução temporal. Registre o pico de RAM do `Atlas.exe` selecionado até terminar a releitura, numa execução separada de qualquer benchmark de terminal.
- Para o custo de CPU do desenho, execute em cada checkout e registre cinco resultados:

```powershell
cargo test --locked --release --bin Atlas map::perf::cpu_frames -- --ignored --exact --nocapture
```

Esse teste mede desenho e tesselação em CPU numa árvore de 2.000 itens, não leitura de disco, GPU nem tempo do primeiro bloco. Comprove que 1 teste executou e preserve o p95 de cada amostra e seu valor em ms. O p95 antigo de 1,97 ms (0.5.0) no roadmap é contexto, não uma comparação válida de 0.7 sem repetição na mesma máquina.

## 4. Critérios de aceite

1. Primeiro bloco da árvore de 100 mil no SSD local em até **1 s**; guarde todas as amostras.
2. Mediana do tempo total e do pico de RAM até **10% acima** da base **em cada cenário**, sem trocar escopo de processo/trilha.
3. `cpu_frames`: **p95 ≤ 4 ms**; conserve a distribuição e os p95 de cada rodada.
4. Exatidão: totais de bytes e contagens iguais ao manifesto em todas as trilhas, sem falhas. Separe os testes de mudanças de permissões, cancelamento e fallback sem elevação; para USN/MFT, exercite diário ausente, reiniciado ou com lacunas.
5. Só ativar caminho rápido se também atingir **pelo menos 20% de ganho no tempo mediano** do cenário que será anunciado: `1 − mediana(candidato)/mediana(base) ≥ 0,20`. O cache de apresentação por si só não demonstra que uma nova enumeração seja mais rápida. Mantenha a leitura paralela autorizada como fallback.

Entregue resultados brutos, ferramenta/commit, método frio/quente, mediana e dispersão. Cenário não medido fica **pendente**, nunca presumido aprovado.
