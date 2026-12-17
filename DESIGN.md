# Atlas 0.4

O mapa distribui todos os pixels disponíveis entre os itens observados. A barra acima do mapa mostra a cobertura de bytes, separada da geometria. Os valores por bloco usam o total identificado como denominador. No começo de uma leitura sem resultados aparece um estado vazio. Nenhuma área é reservada para o que ainda não foi observado.

O seletor mostra capacidade, espaço livre e ocupação. A interface usa Segoe UI com temas escuro e claro, azul por faixa de quantidade de arquivos e contraste âmbar para alertas. O detalhe se adapta ao espaço disponível. Para áreas estreitas, cabeçalhos podem empilhar nome e tamanho. Informações que não couberem ficam disponíveis pelo cursor, pela lista ou pelo zoom.

Os ramos abrem no próprio retângulo a partir do ponto de interação, com movimento reversível e revelação escalonada. O layout estabiliza a ordem de itens com dimensões próximas e a direção de cortes em regiões quase quadradas. Zoom e deslocamento elástico preservam a cobertura do mapa. O Windows pode desativar as animações. O mapa reutiliza textos e o desenho usa recortes compartilhados para reduzir o custo por quadro.

O menu contextual funciona nas duas visualizações. A opção permanente é marcada em vermelho. Cada ação tem sua própria confirmação com o caminho completo. O aplicativo mantém as operações do sistema de arquivos fora da thread de desenho.
