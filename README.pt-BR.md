# Atlas 1.0.0-beta.3 para Windows e macOS

[Roadmap até a 1.0](ROADMAP.pt-BR.md) · [English](README.md)

## Prévia para macOS

[Compilações para Apple Silicon e Intel](https://github.com/vicode360/atlas-disk/actions/workflows/macos.yml) · [Guia e código para Mac](macos/README.md)

O Atlas inclui as ferramentas de limpeza do Macleaner na barra de menus. Clique em uma pasta para abrir os próximos níveis dentro do próprio bloco. Use o histórico local opcional para comparar análises. As imagens de teste têm assinatura ad hoc e ainda não foram notarizadas pela Apple. O ZIP publicado para Windows continua disponível.

## Beta para Windows x64

[Baixar o ZIP portátil e o SHA256SUMS](https://github.com/vicode360/atlas-disk/releases/tag/v1.0.0-beta.3) · [Medições e testes pendentes](docs/beta-validation.md) · [Relatar problema](https://github.com/vicode360/atlas-disk/issues/new/choose)

Na pasta do download, rode o comando abaixo e compare o resultado com o código em `SHA256SUMS`. Se houver diferença, descarte o arquivo.

```powershell
Get-FileHash .\Atlas-1.0.0-beta.3-windows-x64.zip -Algorithm SHA256
```

Extraia o ZIP em uma pasta sua. O executável ainda não tem assinatura digital. Use arquivos descartáveis para testar exclusões. Faltam testes manuais com HD físico, Narrador, VM limpa sem Rust e Lixeira desativada ou cheia.

![Menu de pasta do Atlas com dados fictícios](docs/atlas-map.png)

A interface abre em inglês. Clique em **EN** para mudar para português e em **PT** para voltar ao inglês. A escolha é salva em `%LOCALAPPDATA%\Atlas\language.txt`.

Execute Atlas.exe e clique em um disco. Para analisar só uma pasta, use Escolher pasta ou arraste-a até a janela. A varredura não altera os arquivos. O tema escuro é o padrão. Clique no sol ou na lua para alternar entre claro e escuro. O aplicativo grava a preferência em `%LOCALAPPDATA%\Atlas\theme.txt`. A animação respeita a preferência de efeitos do Windows ao iniciar.

## Explorar o mapa

- O tamanho do bloco representa os bytes alocados. A intensidade do azul indica a contagem de arquivos em faixas de 1, 2–9, 10–99, 100–999, 1.000–9.999, 10.000–99.999 e 100.000 ou mais.
- Clique em uma pasta para revelar o próximo nível no mesmo bloco. Clique no cabeçalho com o nome para recolher. Vários ramos podem ficar abertos. As pastas maiores da raiz já começam expandidas.
- Use a roda para ampliar no cursor, arraste para deslocar e pressione Esc para ajustar. Blocos pequenos podem acionar ampliação automática. Passe o cursor para ver a porcentagem e a contagem de arquivos da pasta.
- Clique com o botão direito numa pasta e escolha **Ver conteúdo** para listar seus itens. O ícone de lista abre a raiz. A lista permite filtrar por nome, copiar o caminho e abrir o Explorador. Um clique em arquivo pede ao Explorador que o localize.
- F5 repete a análise da raiz. Parar preserva a leitura parcial. Nova análise abre a seleção.
- Ctrl+F abre o filtro da pasta exibida na lista. Se a lista estiver fechada, começa pela raiz da análise.
- Clique no ícone de informações ou no aviso do rodapé para consultar as falhas registradas. São guardados na memória até 160 exemplos por análise. Clique em um caminho para copiá-lo ou em Copiar lista para copiar os exemplos.

## Remover arquivos e pastas

Clique com o botão direito no arquivo, na pasta ou no título de uma pasta expandida. O menu também funciona na lista **Conteúdo**. Confira o caminho completo e a ação antes de confirmar. Esc ou **Cancelar** fecha a confirmação.

- **Mover para a Lixeira** usa o Windows após validar o item em NTFS local fixo. O Atlas reconfere a identidade antes do envio e verifica o mesmo objeto na Lixeira depois. O Windows move por caminho e a operação não é atômica com a conferência. Evite alterações simultâneas. Se o Windows sinalizar exclusão direta, o Atlas veta a operação e nunca repete o pedido como exclusão permanente.
- **Excluir permanentemente** exige uma confirmação própria e não pode ser desfeito. A análise precisa estar concluída em uma unidade NTFS local fixa. O Atlas confere o GUID e o número de série da unidade, os identificadores, o tipo, o caminho normalizado e os diretórios ancestrais. O Windows decide as permissões. O nome da pasta, inclusive `Program Files`, não bloqueia a exclusão. Unidades inteiras, pontos de reanálise e itens sem identidade verificada ficam protegidos.
- Para uma pasta, o Atlas primeiro compara o conteúdo com a análise. Depois confere cada item outra vez e remove pela referência já aberta, sem repetir a exclusão pelo nome. Uma entrada nova, ausente ou inacessível interrompe o processo. O que já foi excluído antes da falha não pode ser recuperado pelo Atlas.
- Após a confirmação do Windows, o Atlas atualiza só o ramo afetado e os totais dos pais. O zoom e as outras pastas abertas continuam no lugar. Mover para a Lixeira mantém o espaço ocupado. Uma recusa mantém o mapa disponível. Se um arquivo estiver em uso, feche o aplicativo e tente novamente. F5 continua disponível para conferir mudanças externas. O Atlas só libera a exclusão depois da leitura completa.
- Dentro da sua Lixeira, selecione o item de dados (`$R…`). A exclusão permanente remove apenas o item escolhido e, quando existe, o registro de restauração correspondente (`$I…`). Selecione a pasta da Lixeira ou a pasta da sua conta para esvaziar os arquivos e pastas encontrados nessa unidade. A ação exige confirmação. Itens sem registro também podem ser removidos.
- O Atlas usa uma adaptação do [fastdelete do RustyFiles](https://github.com/gelenmedya/rustyfiles/blob/a70eab8e9cc8d05074a96c5dd9a97a6287bd7222/crates/rf-win/src/fastdelete.rs) sob [licença MIT](docs/RustyFiles-LICENSE.txt). A verificação e a exclusão mostram o progresso separadamente. Excluir os arquivos de um jogo não desinstala o jogo na Steam.

## Interpretar os números

A partir do primeiro item com espaço alocado, o mapa sempre ocupa toda a área disponível, inclusive durante a leitura, após o cancelamento e ao terminar com dados parciais. A área e a porcentagem de cada bloco têm como referência os bytes já encontrados. A área de um filho é proporcional ao seu peso dentro do espaço interno do pai, descontada a faixa do título. Durante a animação, a área converge para o valor mostrado no rótulo.

Para um disco, a porcentagem no rodapé compara o total encontrado com o espaço usado informado pelo Windows no começo. Não é uma estimativa do tempo restante. Se forem identificados 10 GB em 100 GB usados, o rodapé indica 10% e o mapa distribui toda a área entre os 10 GB. Um item de 4 GB representa 40% desse mapa. Para uma pasta isolada, a interface só informa os bytes encontrados.

Unidades em base 1024, como no Explorador. O scanner usa AllocationSize do fluxo principal e contabiliza os bytes de um ID de arquivo uma vez, no primeiro caminho recebido. Em varreduras paralelas esse caminho pode mudar. A contagem de nomes inclui hard links. Pastas sem permissão, fluxos alternativos, metadados do volume e pontos de reanálise podem explicar diferenças. A leitura ocorre em um disco em uso, sem snapshot. Otimizado para NTFS local.

Até 700 itens por pasta são desenhados individualmente. O restante é agregado em Outros itens. A lista apresenta também arquivos de tamanho zero. Pastas com erros podem ficar sem área visível.

## Construir e testar

Rust x64 MSVC, Windows SDK e ferramentas de compilação do Visual Studio.

    cargo build --release --locked
    cargo test --release --locked --bin Atlas
    cargo clippy --release --locked --bin Atlas -- -D warnings
    cargo test --release --locked --bin Atlas cpu_frames -- --ignored --nocapture
    target\release\bench.exe C:\ 10

O benchmark executa só o scanner. O cache do Windows, a atividade no disco e as permissões afetam o tempo de cada leitura. Para comparar, use a mesma raiz, permissões e política de links, e registre a primeira leitura separadamente.

## Implementação

GetFileInformationByHandleEx, lotes de 64 KiB reutilizados por thread e até 10 workers Rayon na interface. O canal limitado separa a enumeração da agregação, que soma as alterações em cada ancestral. O egui mantém apenas os ramos visíveis no modelo de exibição. As animações usam tempo real e o desenho não bloqueia a continuação da varredura.

https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_both_dir_info


Os testes padrão simulam a etapa final. Os dois testes de remoção real rodam na integração contínua em máquinas virtuais descartáveis com Windows e NTFS. Eles enviam à Lixeira e excluem permanentemente apenas os próprios dados de teste e conferem um arquivo externo de controle. Consulte o resultado do teste do Windows.

## Busca global e seleção

Pressione **Ctrl+K** para buscar na análise aberta. A lista inclui os arquivos agrupados em “Outros itens” e entradas com zero bytes alocados. Os blocos correspondentes e as pastas ancestrais ficam no lugar; os demais escurecem. **Esc** volta ao mesmo enquadramento e à mesma lista. **Ctrl+F** continua filtrando uma pasta.

Combine termos: `*.mp4 >5GB`, `ext:pdf`, `"notas do projeto"` ou `age:<30d`. O tamanho compara bytes alocados; `GB` é decimal e `GiB`, binário. A idade usa a última modificação e a data de início mostrada na sintaxe da busca. `age:1y` significa pelo menos 365 dias.

Use Ctrl para alternar itens, Shift para selecionar um intervalo, ou setas e Espaço nos resultados. A seleção serve para conferir e copiar caminhos, não para excluir. O total da pasta inclui os descendentes analisados e só conta uma vez a alocação de um arquivo com hard links e identidade conhecida.

## Mapa ao vivo e camadas de cor (prévia)

- Abra **Camadas e mapa ao vivo** e ative **Acompanhar esta origem** para esta sessão em NTFS local. O Atlas agrupa as mudanças e relê as pastas afetadas em segundo plano. Uma atualização perdida ou incompleta dispara nova varredura completa; F5 também solicita uma. O zoom e a posição do mapa são preservados quando possível. Se o volume ou a pasta não for mais o original, selecione novamente.
- O modo ao vivo é só para consulta. Para remover um item, desative o modo ao vivo e pressione F5 para fazer uma nova varredura. Links físicos que aparecem em mais de um caminho contam uma vez; o Atlas usa o arquivo aberto para conferir os bytes alocados.
- Escolha **Densidade**, **Tipo de arquivo** ou **Idade**. A área dos blocos continua representando bytes alocados. A legenda e as informações ao passar o cursor identificam as categorias. O Atlas respeita a preferência do Windows por menos animações ao iniciar e também oferece um controle na barra.
- Os testes nativos do Windows usam arquivos sintéticos. A matriz completa de Windows 10/11, discos removíveis e validação visual e de acessibilidade ainda não foi concluída.

## Histórico local e revisão de duplicatas (prévia)

Abra **Camadas e mapa ao vivo** para encontrar **Histórico de uso** e **Revisão de duplicatas**. O histórico começa desativado. Ao ativá-lo, salve análises concluídas e compare retratos da mesma origem NTFS local verificada. O painel mostra data, cobertura, variação exata em bytes alocados, renomeações e resultados desconhecidos quando o acesso foi perdido. É possível apagar um retrato, limpar todo o histórico ou desativá-lo para apagar seu arquivo local. Ao gravar, o Atlas aplica os limites de seis retratos por origem, 24 no total e 30 dias. O histórico guarda metadados de pastas e identidades do volume e da origem sem criptografia. Não guarda conteúdo e não recupera arquivos. Limites da prévia: 120.000 pastas por retrato e 32 MiB no total. Se a gravação do histórico for interrompida ou faltar espaço, os metadados podem ficar ilegíveis. Nesse caso, limpe o histórico e salve um novo retrato. Isso não altera os arquivos analisados.

Inicie **Procurar arquivos idênticos** apenas quando quiser comparar o conteúdo dos arquivos. Os resultados exigem o mesmo tamanho lógico, um hash temporário e igualdade byte a byte. Revise os grupos ou copie os caminhos. Não há opção de excluir. O Atlas ignora arquivos alterados, inacessíveis, disponíveis apenas na nuvem e links físicos extras para o mesmo arquivo. É possível cancelar durante a comparação.


## Cache local opcional (prévia)

Abra **Configurações do cache local** para guardar ou apagar uma prévia da última análise concluída. O padrão é desativado. O cache guarda nomes, tamanhos e identificadores da origem em texto simples, numa pasta de configurações verificada em NTFS local fixo. Só um processo do Atlas pode usar o cache por vez. Desativar ou limpar apaga as prévias, inclusive arquivos temporários abandonados. Ao escolher a mesma origem NTFS local fixa, o Atlas pode mostrar a data e o mapa anterior, somente para leitura, enquanto faz uma nova análise. Cache de outra origem ou volume, ou danificado, não é usado. A busca, a inspeção de itens e qualquer exclusão usam somente a análise nova.

## Benchmark NTFS

Compile com `cargo build --release --locked --bin bench`. Em uma árvore sintética, `bench.exe <pasta> --ntfs` compara os identificadores com a [enumeração da MFT](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data), lê o [diário USN](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_read_usn_journal), atualiza os ramos afetados e compara o resultado com outra leitura completa. As consultas abrangem o volume em modo de leitura. O benchmark descarta registros alheios à árvore, imprime apenas métricas agregadas e não pede elevação. `ntfs=fallback` indica que a leitura normal rodou sem validar o caminho rápido. Siga o [protocolo de medição](docs/Atlas-0.7-protocolo-de-benchmark.md) antes de interpretar os tempos. O Atlas.exe continua usando o scanner normal.

## Desinstalar e apagar dados locais

Feche o Atlas e remova a pasta extraída. Para apagar também as preferências, as prévias e o histórico, abra `%LOCALAPPDATA%\Atlas` no Explorador, confira o caminho e remova a pasta do aplicativo. Isso apaga os retratos locais. Os arquivos analisados continuam onde estão.

O código do Atlas usa a [licença MIT](LICENSE). O ZIP inclui os avisos em `THIRD-PARTY-NOTICES.txt` e as versões das dependências em `build.json`. Veja [Suporte](SUPPORT.md) e o [canal privado de segurança](SECURITY.md).
