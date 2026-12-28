### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The sentences of Garim's Windows installer. The app never shows them:
# platform/windows/scripts/installer_messages.ps1 turns them into the
# installer's messages when it is built, and accepts only one-line
# messages: no attribute, no percent sign, and no placeable except
# { $names } (the programs found holding Garim's files) in
# installer-in-use-named and installer-in-use-named-more, once each.
# installer-registration-failed is appended to the installer's own error.
# installer-needs-x64 and installer-needs-arm64, one per Setup, replace
# Inno Setup's own sentence for a computer that Setup refuses before it
# starts (the wrong processor, a 32-bit Windows, or a Windows older than
# the least it supports).

# draft (Windows installer): not yet confirmed by the maintainer
installer-no-close-applications = O instalador do Garim não fecha outros apps. Execute-o de novo sem a opção (/CLOSEAPPLICATIONS) ou o arquivo de configurações que manda fechá-los.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = O Garim está aberto. Encerre-o pelo ícone na bandeja do sistema e tente de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Apps usando a Garim Camera: { $names }. Feche todas as janelas de cada um e tente de novo. Se esta mensagem voltar, aguarde um minuto e tente de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Apps usando a Garim Camera: { $names } e outros. Feche todas as janelas de cada um e tente de novo. Se esta mensagem voltar, aguarde um minuto e tente de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Um app em outra conta está usando a Garim Camera. Saia dessa conta, ou feche o navegador e os apps de reunião dela, e tente de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = O Garim, ou um app que usou uma câmera desde que foi aberto (um navegador ou um app de reunião), ainda está aberto. Feche todas as janelas dele e tente de novo. Se esta mensagem voltar, aguarde um minuto e tente de novo. O Garim também pode estar em execução em outra conta.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Uma versão mais nova do Garim já está instalada. Remova-a antes de instalar esta versão.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = O Garim só se instala na própria pasta dentro de Arquivos de Programas (Program Files).
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = A pasta do Garim tem permissões incomuns. Remova a pasta e execute o instalador de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = O instalador do Garim precisa do Windows 10 de 64 bits versão 21H2 ou posterior em um processador Intel ou AMD (x64). Este computador não atende a esse requisito.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = O instalador do Garim para Arm precisa do Windows 11 em um processador Arm (ARM64). Este computador não atende a esse requisito.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Consulte o README se esta versão do Garim não estiver assinada.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Suas configurações foram mantidas.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Abra o Garim pelo menu Iniciar.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = O Garim precisa do runtime do Microsoft Visual C++, um componente gratuito da Microsoft que este computador ainda não tem, ou tem em uma versão mais antiga. Ele é instalado uma vez por computador. Baixe-o no endereço abaixo e instale-o, depois execute o instalador do Garim de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Baixar e instalar
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Isto baixa o runtime do Microsoft Visual C++ da Microsoft, no endereço acima, e o instala. É software da Microsoft e está sujeito aos termos da Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Baixando da Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = O instalador da Microsoft está em execução...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = O runtime foi instalado. Clique em “Instalar” para continuar.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = O runtime foi instalado. Clique em “Instalar” para continuar e reinicie o Windows antes de abrir o Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Outra instalação estava em andamento, ou o instalador da Microsoft foi fechado. Aguarde um momento e clique no botão de novo.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Não foi possível baixar ou instalar o runtime. Instale-o você mesmo pelo endereço acima e depois clique em “Instalar”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = O runtime ainda não está instalado. Use o botão acima, ou instale-o você mesmo pelo endereço acima, e depois clique em “Instalar”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = O runtime ainda não está instalado. Instale-o você mesmo pelo endereço acima e depois clique em “Instalar”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = O Garim precisa do runtime do Microsoft Visual C++, um componente gratuito da Microsoft que este computador ainda não tem, ou tem em uma versão mais antiga. Ele é instalado uma vez por computador.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = O que o instalador faz
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Leia isto antes que qualquer coisa seja instalada.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = O instalador coloca o Garim na própria pasta dentro de Arquivos de Programas (Program Files) e o adiciona ao menu Iniciar, para todos os usuários deste computador.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Ele registra uma câmera chamada Garim Camera para todos os usuários deste computador. Os apps que listam câmeras podem então mostrá-la.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Para remover tudo isso, desinstale o Garim pela lista de apps instalados do Windows, em Configurações > Aplicativos. A pasta com suas configurações do Garim é mantida.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Com as atualizações automáticas ativadas (o padrão), o Garim pergunta ao GitHub se existe uma versão mais nova, pouco depois de iniciar e cerca de uma vez por dia enquanto está em execução. Ele baixa a versão mais nova sozinho e, depois de avisar na janela dele, inicia o instalador dessa versão. O Windows então pede que você permita.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Essas solicitações não levam nada sobre você ou este computador além do que qualquer solicitação leva: o GitHub vê seu endereço de rede, e um download mostra que esta cópia não é a mais nova. Para desativar tudo isso, abra Configurações no Garim e desative Atualizações automáticas. A declaração de privacidade:
