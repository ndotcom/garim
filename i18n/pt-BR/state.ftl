### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Rosto coberto
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Rosto coberto · { $app }
state-badge-resting = Em repouso
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Pré-visualizando
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Fechando a câmera
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Câmera não liberada
state-badge-setup-needed = Requer configuração
state-badge-normal-camera = Câmera comum em uso
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Câmera comum em uso · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Procurando um rosto
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Procurando um rosto · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Parado
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Preparando
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Preparando · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Ninguém na imagem
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Ninguém na imagem · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Cobertura indisponível
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Imagem de outro app
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Não conectado
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Verifique a câmera
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Nenhuma câmera
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Verifique a câmera
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Cobertura desativada
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Cobertura desativada · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Seu rosto aparece sem cobertura em { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Nenhum rosto encontrado, então a imagem está desfocada
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Nenhum rosto encontrado. A imagem continua desfocada enquanto o Garim não puder confirmar que o ícone dele está na bandeja do sistema
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Nenhum rosto encontrado, então uma imagem preta está sendo enviada
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Não é possível encontrar um rosto, então a imagem enviada está congelada na última cena
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Nenhum rosto encontrado, então a imagem está saindo como está
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Não é possível aplicar a máscara agora, então a imagem enviada está congelada na última cena
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = O rosto ainda não tem máscara, então está desfocado
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = A cobertura “Máscara” não pode ser usada, então os rostos estão desfocados
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Um rosto está sem máscara agora, então ele está visível
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = A cobertura está em “Nenhuma”, mas isso não tem efeito enquanto o Garim não puder confirmar que o ícone dele está na bandeja do sistema
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = O fundo está sendo preparado, então a imagem inteira está desfocada
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = O fundo está sendo preparado, então só a imagem de fundo está sendo enviada
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = O fundo está sendo preparado, então só uma imagem de uma só cor está sendo enviada
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = O efeito de fundo não pode ser executado, então a imagem inteira está desfocada
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = O efeito de fundo não pode ser executado, então só a imagem de fundo está sendo enviada
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = O efeito de fundo não pode ser executado, então só uma imagem de uma só cor está sendo enviada
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Não é possível usar imagens maiores que 15 MB
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Não é possível usar imagens com mais de 4096 pixels de lado
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Este arquivo não pode ser lido como imagem PNG ou JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Não há nada nesta imagem para desenhar
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Não foi possível salvar sua imagem, então ela não está sendo usada
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Não foi possível remover a cópia da imagem
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Sua imagem não foi encontrada. Escolha-a de novo
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Sua imagem não cobre o rosto inteiro
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Nenhum rosto encontrado. Com a opção atual, a imagem sairia como está
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = O Garim parou. O app de reunião ainda pode mostrar sua última imagem, com o rosto sem cobertura
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = A cobertura está em “Nenhuma”, então os rostos são enviados sem cobertura
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = A cobertura está em “Nenhuma”. Os rostos não são cobertos
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = O Garim não está enviando vídeo
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Não foi possível cobrir os rostos, então a câmera foi desligada
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = O Garim não conseguiu se preparar para abrir a câmera. Tente de novo ou encerre o Garim e abra-o de novo
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Não foi possível iniciar a cobertura dos rostos, então uma imagem vazia está sendo enviada
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Outro app está enviando imagens para a Garim Camera. Esta não é a imagem do Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = O Garim não consegue enviar a imagem para a Garim Camera. Nada está saindo para os apps de reunião
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Não é possível abrir a câmera. Outro app pode estar usando-a, ou ela foi desconectada
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = A câmera não está fornecendo uma imagem que o Garim possa usar
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Nenhuma câmera conectada. Conecte uma e clique em “Tentar de novo”
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = O Garim não consegue usar o formato de imagem desta câmera
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Não foi possível iniciar a cobertura dos rostos. A câmera não foi ligada
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = O Garim começa assim que você permitir o acesso à câmera
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = A câmera escolhida não foi encontrada. Conecte-a ou escolha outra
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = O Garim não conseguiu liberar a câmera. Se você encerrar o Garim, a câmera será liberada
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Escolha a Garim Camera nas configurações de câmera do seu app de reunião
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Esta cópia do Garim não pode se atualizar. Em “Configurações” > “Versão” você vê o que fazer
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = A atualização não foi instalada. Em “Configurações” > “Versão” você vê o que fazer
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Fechar mensagem

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] O acesso à câmera está desativado
        [windows] O acesso à câmera está desativado
       *[linux] Sem permissão para abrir a câmera
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Ative o acesso à câmera para o Garim em Ajustes do Sistema. Depois encerre o Garim e abra-o de novo
        [windows] Ative o acesso à câmera para aplicativos da área de trabalho em Configurações
       *[linux] Verifique se sua conta pode usar a câmera
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Abrir configurações da câmera
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Como trocar
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Tentar de novo
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Escolher câmera
