### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Recentemente fui a um encontro às cegas com uma pessoa especial—alguém com quem eu espero muito que as coisas deem certo. Há pouco tempo, ela comentou que usar máscara durante sete horas de aulas por vídeo todos os dias estava prejudicando muito a pele dela.
about-readme-2 = Fiquei pensando no que eu poderia fazer para ajudar. Como escrever código é praticamente a única coisa em que sou bom, decidi criar isto eu mesmo. Achei que poderia facilitar um pouco as coisas se parecesse que você está usando uma máscara na tela, sem precisar colocar uma de verdade.
about-readme-3 = Sabendo que provavelmente há outras pessoas com o mesmo problema, decidi deixar gratuito para todos. Em vez de pagar uma taxa, se esta ferramenta ajudar você nem que seja um pouco, reserve um momento para nos desejar sorte. Aproveite!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Criado por
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Nome
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Apelido
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Desenvolvo sites e aplicativos e presto consultoria. Contatos sobre desenvolvimento são sempre bem-vindos.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Site
# draft (A4-6): not yet confirmed by the maintainer
about-email = E-mail
# draft (A4-6): not yet confirmed by the maintainer
about-version = Versão

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Verificar agora
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Ao clicar aqui, o Garim pergunta uma vez ao GitHub se existe uma versão mais nova. O GitHub e os serviços que atestam o certificado dele podem ver o endereço IP deste computador, e o serviço de nomes (DNS) da rede pode ver qual site é consultado.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = O Garim pergunta ao GitHub cerca de uma vez por dia se existe uma versão mais nova. O GitHub e os serviços que atestam o certificado dele podem ver o endereço IP deste computador, e o serviço de nomes (DNS) da rede pode ver qual site é consultado. Você pode desativar isso em Configurações.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Esta cópia do Garim não verifica atualizações sozinha.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Esta cópia do Garim não pode se atualizar. Encerre o Garim, abra a imagem de disco do Garim que você baixou, arraste o Garim dela para a pasta “Aplicativos” (substituindo o que estiver lá) e depois abra-o a partir dali.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Verificando atualizações…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Você tem a versão mais recente
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Nova versão disponível: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Não foi possível verificar
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Esta versão do Garim é antiga demais para ler os detalhes da atualização. Veja a página de versões.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Versões
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = O Garim mantém um log do que fez, com o horário de cada ação e sem imagens. Se você relatar um problema, os arquivos desta pasta vão ajudar.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Abrir pasta de logs

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Instalar agora
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Nova versão disponível: { $version }. O Garim não pode instalá-la neste Mac.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Nova versão disponível: { $version }. Ela poderá ser instalada quando a Garim Camera estiver ativada.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Nova versão disponível: { $version }. O Garim não pode ser alterado no local onde está.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Nova versão disponível: { $version }. Esta cópia do Garim não pode instalar novas versões.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Nova versão disponível: { $version }. Clique em “Instalar agora” para baixá-la e instalá-la.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Baixando a nova versão: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = A nova versão foi baixada: { $version }. Quando a janela do Garim estiver fechada e nenhum app estiver usando a câmera, o Garim tentará instalá-la.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = A nova versão foi baixada: { $version }. Clique em “Instalar agora” para instalá-la.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = A nova versão foi baixada: { $version }. Clique em “Instalar agora” para instalá-la. Caso contrário, na próxima vez que a janela do Garim for aberta e nenhum app estiver usando a Garim Camera, o Garim avisará e depois tentará instalá-la.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = A nova versão foi baixada: { $version }. Ela não pode ser instalada enquanto um app estiver usando a câmera.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Instalando: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Não foi possível instalar: { $version }. Quando o Garim for reiniciado, ele tentará de novo.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Não foi possível instalar: { $version }. Depois que o Garim for reiniciado, ela poderá ser instalada de novo.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Não foi possível instalar: { $version }. Baixe-a na página de versões.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Não foi possível baixar a nova versão: { $version }. O Garim tentará de novo mais tarde.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Não foi possível baixar a nova versão: { $version }. Clique em “Instalar agora” para tentar de novo.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Não foi possível baixar a nova versão: { $version }. Baixe-a na página de versões.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Sair desta tela interrompe a instalação.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = O Garim está iniciando o instalador. O Windows vai pedir sua aprovação.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Um app está usando a Garim Camera, então o Garim continua aberto e o instalador vai parar sem instalar.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Um app está usando a Garim Camera. Feche-o e depois instale.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Não foi possível instalar a atualização. Encerre o Garim e execute o instalador da página de versões; se um app estiver usando a Garim Camera, feche-o antes.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = A atualização não foi instalada.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = O Garim foi atualizado para { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Não foi possível instalar a atualização porque um app estava usando a Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = A atualização não terminou. Execute o instalador da página de versões.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = A atualização não terminou.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = A versão { $version } será instalada em breve.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Pular
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Instale o Garim de novo
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Não foi possível concluir a atualização. Baixe o Garim na página de versões e instale-o de novo. O Garim será encerrado quando esta janela for fechada.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = A atualização foi interrompida
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = O Garim pode ou não continuar instalado. Se o Garim não abrir, baixe-o na página de versões e instale-o de novo. O Garim será encerrado quando esta janela for fechada.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Licenças de código aberto
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = O Garim é distribuído sob a GNU General Public License, versão 3 ou posterior, e não tem garantia. As partes que ele inclui mantêm suas próprias licenças.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = O Garim é software livre: você pode compartilhá-lo e modificá-lo nos termos da GNU General Public License, versão 3 ou qualquer versão posterior. Ele não tem nenhuma garantia.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = As partes listadas abaixo mantêm suas próprias licenças. O texto da licença do próprio Garim acompanha o Garim; a GNU General Public License também pode ser lida em { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Ler a GPL completa
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = O que acompanha o Garim
# A name.
licences-yunet = YuNet
# A name.
licences-face-landmarks = MediaPipe Face Landmarker
# A name.
licences-selfie-landscape = MediaPipe Selfie Segmenter (landscape)
# A name.
licences-selfie-multiclass = MediaPipe Selfie Multiclass
# A name.
licences-onnx-runtime = ONNX Runtime
# A licence line in words; keep the identifier as it is.
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-licence = MIT, com os avisos das partes que inclui
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT para os ícones do Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 ou MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Imagens de fundo padrão
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Criadas com o gerador de imagens da OpenAI; GPL-3.0-or-later, na medida em que estejam sujeitas a direitos autorais
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Domínio público
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = As bibliotecas Rust com que o Garim é feito
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Suas próprias licenças

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License
