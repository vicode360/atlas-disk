# Atlas · Roadmap

Acompanhe a [validação da beta e as pendências](docs/beta-validation.md). As listas abaixo registram os critérios planejados.

[English](ROADMAP.md) · [Guia do Atlas](README.pt-BR.md)

**17 de dezembro de 2026** · Windows x64 · Rust + egui · Base `0.5.0` (`c900275`)

## Da primeira leitura à versão estável

**Meta da 1.0** · Escolher um disco, descobrir o que cresceu desde a última análise e decidir o que remover. O mapa responde durante a leitura e o usuário mantém o controle de cada exclusão.

A 0.5.0 é a versão do código. Ainda não há tags de lançamento. As próximas versões são propostas, sem datas fixas. Cada etapa avança quando os critérios abaixo forem verificados.

| Versão | O que muda | Etapa |
| --- | --- | --- |
| `0.5.0` | Mapa progressivo, lista e exclusão individual | Implementada |
| `0.5.1` | Proteção contra exclusão incorreta e CI no Windows | Próxima |
| `0.6.0` | Busca no mapa e seleção múltipla | Planejada |
| `0.7.0` | Reabertura rápida e medições reproduzíveis | Planejada |
| `0.8.0` | Atualização ao vivo e camadas de cor | Planejada |
| `0.9.0` | Comparação entre análises e revisão de duplicatas | Planejada |
| `1.0.0-beta.1` | Primeiro teste público após autorização | Prévia |
| `1.0.0-rc.1` | Ensaio completo da distribuição | Candidata |
| `1.0.0` | Pacote portátil verificado e suporte | Estável |

### O que preservar em toda versão

- **Mapa contínuo.** Desde o primeiro byte medido, os blocos ocupam 100% da área. Com 10 GB mapeados, uma pasta de 4 GB ocupa 40% do mapa. A cobertura do disco é um indicador separado.
- **Contexto visível.** O clique expande no próprio bloco. O título recolhe o ramo. Nome e tamanho ficam à vista quando couberem. Detalhes aparecem sob demanda. Inglês e tema escuro continuam como padrão, com português e tema claro.
- **Controle local.** A leitura só começa após a escolha da origem. Nenhuma telemetria por padrão. Lixeira e exclusão permanente exigem confirmações distintas. Uma falha da Lixeira encerra a operação.

**Escopo inicial** · Windows 11 x64 em NTFS local como alvo de homologação. Publicar as versões efetivamente testadas. Outras unidades recebem indicação de limitações.

## 0.5.1 · Segurança e repositório

Começar pelo risco mais alto. Mesmo que o disco mude durante a confirmação, o Atlas deve interromper uma remoção quando não conseguir validar o destino.

### Primeiros três pull requests

- [ ] **PR 1 · Proteção de arquivos.** Em `src/removal.rs`, verificar volume, ID, tipo e diretórios ancestrais até a operação final. Testar substituição do item, troca de unidade, junções, pasta protegida, cancelamento e falha parcial. Revalidar, informar o resultado e reler a área afetada.
- [ ] **PR 2 · Integração contínua.** Criar `.github/workflows/ci.yml` para PRs e `main` em Windows x64 com MSVC, Rust estável e `Cargo.lock` versionado. Verificar também links relativos, exemplos e as duas traduções.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release --all-targets
cargo build --locked --release --bin Atlas
```

- [ ] **PR 3 · Comunidade.** Preparar `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `SUPPORT.md` e `CHANGELOG.md`. Incluir formulários de bug e sugestão em `.github/ISSUE_TEMPLATE/` e um modelo de PR. Pedir exemplos sintéticos, sem caminhos pessoais. Seguir o [guia de comunidade](https://docs.github.com/en/communities/setting-up-your-project-for-healthy-contributions/about-community-profiles-for-public-repositories).

### Rotina de manutenção

- [ ] Criar um [milestone](https://docs.github.com/en/issues/using-labels-and-milestones-to-track-work/about-milestones) por versão. Cada issue recebe responsável, área, prioridade, passos de reprodução ou objetivo e teste de aceite. Vincular o PR, registrar testes e seguir [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), como `fix(scan): count hard links once`.
- [ ] Proteger `main` e tags `v*` com [regras](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets) quando disponíveis. Exigir PR e CI verde, bloquear exclusão e push forçado. Pedir segunda revisão para remoção e publicação quando houver outro mantenedor. Com um só, registrar a revisão manual.
- [ ] Aplicar [permissões mínimas no Actions](https://docs.github.com/en/actions/reference/security/secure-use). Fixar ações externas pelo SHA completo e isolar contribuições de forks de segredos e escrita. Configurar [Dependabot](https://docs.github.com/en/code-security/dependabot/dependabot-version-updates/configuring-dependabot-version-updates) semanal para Cargo e Actions. Auditar dependências e licenças com `cargo deny`.
- [ ] Antes da beta, separar a publicação em `.github/workflows/release.yml`. Validar a tag contra a versão do pacote e um commit aprovado de `main`. Restringir a escrita ao trabalho que cria o rascunho. A publicação final exige revisão humana.

**Aceite** · Um teste com falha impede a integração do PR, com conferência manual onde faltarem regras automáticas. A compilação limpa passa. Em ambiente descartável, trocar o alvo durante a confirmação preserva o item novo e qualquer arquivo externo.

## Encontrar arquivos mais rápido

### 0.6.0 · Busca e seleção múltipla

- [ ] Abrir a busca global com `Ctrl+K`. Aceitar nome, extensão, tamanho e idade, como `*.mp4 >5GB` e `age:1y`. Explicar a unidade e a data de referência. Preservar `Ctrl+F` na lista.
- [ ] Escurecer os demais blocos sem mover as pastas. Incluir resultados agrupados em “Outros itens” e arquivos de zero bytes na lista. `Esc` restaura o enquadramento e os ramos abertos.
- [ ] Permitir seleção com Ctrl, Shift e teclado. Mostrar o total sem contar duas vezes um descendente ou hard link. Começar com inspeção e cópia de caminhos. Manter a exclusão individual.

**Aceite** · Em uma árvore conhecida, mapa e lista indicam os mesmos resultados. Trocar de idioma, interromper a leitura ou refazer a busca mantém a interface utilizável e descarta resultados antigos.

### 0.7.0 · Cache e velocidade

- [ ] Adicionar cache local opcional, versionado e apagável. Após escolher a mesma raiz, mostrar a data do cache e atualizar em segundo plano. Bloquear remoção até validar o item atual. Descartar dados corrompidos ou de outro volume.
- [ ] Comparar a leitura paralela atual com protótipos de [MFT](https://learn.microsoft.com/en-us/windows/win32/fileio/master-file-table) e [USN Journal](https://learn.microsoft.com/en-us/windows/win32/fileio/change-journals). Só adotar o caminho rápido se preservar permissões, totais e cancelamento. Manter leitura completa sem elevação quando o diário falhar, mudar ou tiver lacunas.

### Como medir

Usar árvores sintéticas de 100 mil e 1 milhão de entradas. Registrar CPU, RAM, modelo do disco, Windows, Rust e commit. Separar leituras frias e aquecidas. Comparar cinco execuções de cada versão no mesmo computador com `bench.exe <pasta> 1 4 10`.

| Medida | Meta proposta para a máquina de referência |
| --- | --- |
| Primeiro bloco | Até 1 s na árvore de 100 mil, em SSD local |
| Tempo total e pico de RAM | Medianas até 10% acima da base em cada cenário |
| CPU do mapa | p95 de até 4 ms no teste `cpu_frames` de 2.000 itens |
| Exatidão | Totais iguais ao conjunto de referência estático |

**Aceite** · Medir o primeiro bloco na interface e a memória no processo. Publicar método e resultados. Ativar a nova leitura apenas com ganho de pelo menos 20% no tempo mediano do cenário anunciado e metas da tabela atendidas.

Na 0.5.0, `cpu_frames` mediu 1,97 ms no p95 em uma execução local de desenho e tesselação na CPU. Medir a leitura do disco à parte.

## Descobrir o que mudou

### 0.8.0 · Mapa ao vivo

- [ ] Acompanhar a raiz aberta enquanto o usuário quiser. Agrupar alterações em rajadas, recalcular os ramos afetados e manter o zoom. Pausar o trabalho ao trocar de raiz e descartar eventos da análise anterior.
- [ ] Sinalizar dados desatualizados se o disco sair, a fila lotar ou as permissões mudarem. Reconciliar com uma nova leitura. Manter `F5` disponível.
- [ ] Reunir densidade, tipo e idade em um seletor de camadas. A área continua representando bytes alocados. Usar legenda e texto para que a leitura funcione sem depender da cor.
- [ ] Animar o ajuste dos blocos a partir do ponto de interação. Permitir interromper a transição com outro clique e respeitar a preferência de movimento reduzido. Parar de redesenhar quando o mapa estiver estático.

**Aceite** · Criar, mover, renomear e remover 1.000 entradas de teste. Após a fila esvaziar, comparar com uma análise completa da mesma árvore em repouso. Totais e caminhos devem coincidir, inclusive após perda simulada de eventos.

### 0.9.0 · Histórico e duplicatas

- [ ] **Time Machine.** Salvar, comparar e apagar retratos locais por volume e raiz. Mostrar quanto cada pasta cresceu ou diminuiu, com datas e cobertura. Definir limite de retenção e permitir limpar todos os registros. Histórico desativado por padrão.
- [ ] Tratar renomeações, hard links e acessos perdidos. Se uma pasta ficou inacessível, marcar a diferença como desconhecida. Histórico guarda metadados e não recupera arquivos.
- [ ] **Duplicatas.** Sob demanda, agrupar por tamanho lógico, comparar hashes e confirmar byte a byte. Ignorar hard links do mesmo arquivo, itens que mudaram e arquivos disponíveis apenas na nuvem. Permitir cancelar e revisar cada grupo.

**Aceite** · No cenário de teste, adicionar 2 GB e remover 500 MB deve gerar a variação exata em bytes. Renomear conserva o total. Dois arquivos de mesmo tamanho e conteúdo diferente nunca aparecem como duplicatas confirmadas.

**Teste com pessoas** · Entregar dois retratos fictícios aos testadores da beta. Pedir que encontrem a pasta que mais cresceu, expliquem o aumento e identifiquem uma cópia idêntica sem apagar nada. Registrar erros e pontos de dúvida.

### Depois da 1.0

Priorizar pelo retorno da beta. Avaliar sugestões de limpeza, restauração pela Lixeira, ações em lote e prévias com isolamento próprio. Também ficam no backlog o minimapa, temas extras, seleção por arraste, instalador, WinGet e atualização automática assinada.

## Beta pública e versão candidata

### 1.0.0-beta.1 · Antes de abrir o repositório

- [ ] O responsável aprova a [licença](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository) e a mudança de visibilidade em decisões separadas. Incluir `LICENSE`, metadados do pacote e avisos de terceiros. Conferir direitos de ícones, fontes e imagens.
- [ ] Auditar histórico Git, autores, issues, anexos, artefatos e [logs do Actions antes de mudar a visibilidade](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/managing-repository-settings/setting-repository-visibility). Remover dados pessoais e revogar qualquer credencial exposta. Usar capturas com arquivos fictícios.
- [ ] Preparar descrição, tópicos, README em inglês e português, download, verificação, limitações e instruções de desinstalação. Explicar o que fica em `%LOCALAPPDATA%\Atlas` e como apagar.
- [ ] Configurar [alertas, detecção de segredos e proteção de push](https://docs.github.com/en/repositories/creating-and-managing-repositories/best-practices-for-repositories), [CodeQL para Rust e Actions](https://docs.github.com/en/code-security/reference/code-scanning/workflow-configuration-options) e um [canal privado de segurança](https://docs.github.com/en/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability) conforme disponibilidade. Testar o canal indicado em `SECURITY.md`.

**Aceite da beta** · Passar pela matriz abaixo e resolver todos os P0 e P1 antes do primeiro download público. Publicar como pré-lançamento, colher relatos de pelo menos três testadores externos e registrar os resultados antes de avançar à candidata.

### Matriz mínima de validação

| Área | Evidência necessária |
| --- | --- |
| Windows | VM limpa, conta comum, sem Rust instalado. Abrir e reabrir o app extraído em SSD. Testar também em HD. |
| Leitura | Unicode, caminhos longos, pastas vazias, arquivos esparsos e compactados, links, acesso negado e interrupção. |
| Interface | EN e PT-BR, claro e escuro, 700 × 470, DPI de 100%, 150% e 200%, teclado, Narrador e movimento reduzido. |
| Exclusão | Apenas em VM descartável. Testar Lixeira disponível e indisponível, remoção permanente e cancelamento. Conservar sentinelas fora do alvo. |

### 1.0.0-rc.1 · Congelar funcionalidades

Repetir a matriz no pacote da candidata. Testar migração de preferências da 0.5.0, descarte de cache incompatível e retorno à versão anterior. Ensaiar a publicação abaixo. Qualquer correção no pacote exige outra candidata e novos testes.

## 1.0.0 · Lançamento estável

**Decisão de lançamento** · O mantenedor confirma a matriz, as medições, a licença e os links de suporte. Cada pendência tem responsável. Qualquer P0 ou P1 em aberto bloqueia a versão estável.

| Prioridade | Exemplo | Ação |
| --- | --- | --- |
| P0 | Perda de dados, alvo incorreto ou pacote adulterado | Suspender distribuição e investigar |
| P1 | Falha ao abrir, travamento recorrente ou total incorreto reproduzível | Corrigir e repetir o teste antes de lançar |
| P2 | Defeito visual com alternativa funcional | Documentar e agendar correção |

### Checklist de publicação

- [ ] **1. Fixar a versão.** Conferir o diff da última candidata, `Cargo.toml`, `Cargo.lock`, propriedades do EXE, changelog e notas EN/PT-BR. Criar tag assinada `v1.0.0` no commit aprovado com CI verde.
- [ ] **2. Gerar o pacote.** Compilar a tag em ambiente Windows limpo com versão fixa do Rust. Se houver certificado, [assinar e verificar o EXE](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) antes de empacotar. Caso contrário, informar que o binário não tem assinatura Authenticode.
- [ ] **3. Preparar o rascunho.** Anexar `Atlas-1.0.0-windows-x64.zip` com `Atlas.exe`, guia, licença e avisos. Publicar também `SHA256SUMS`, inventário de componentes em SPDX e [atestado de procedência](https://docs.github.com/en/actions/concepts/security/artifact-attestations) quando disponível. Excluir `bench.exe`, dados de teste e logs.
- [ ] **4. Validar o download.** Baixar o ZIP do rascunho, comparar o SHA-256 e repetir a matriz no pacote exato. Um hash divergente interrompe a publicação. Registrar o resultado, a versão do Windows e o commit.

```powershell
Get-FileHash .\Atlas-1.0.0-windows-x64.zip -Algorithm SHA256
```

- [ ] **5. Publicar.** Incluir novidades, limitações e como pedir ajuda. Ativar [releases imutáveis](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases) quando disponíveis. [Publicar a versão estável](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository) como mais recente e conferir os links de download e o hash sem login.

### Após o lançamento

Acompanhar relatos por 72 horas e revisar issues semanalmente. Em caso de P0, avisar os usuários, retirar a recomendação da versão afetada e indicar a última versão segura, se existir. Tratar vulnerabilidades em privado até a divulgação coordenada.

Usar [SemVer](https://semver.org/) para o contrato de compatibilidade documentado. Uma correção vira `1.0.1`, uma função compatível vira `1.1.0` e uma quebra de compatibilidade vira `2.0.0`. Preservar tags e arquivos publicados.
