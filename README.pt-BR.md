<div align="center">

<h1>Smooth for Linux</h1>

<p><strong>Port não oficial para Linux do <a href="https://github.com/fursonek/smooth">fursonek/smooth</a></strong> — uma barra flutuante de ilhas em vidro com uma pílula central dinâmica que cresce no que você precisar.</p>

<p>
  🇺🇸 <a href="README.md">English</a> | 🇧🇷 <strong>Português (Brasil)</strong>
</p>

<p>
  <img src="https://img.shields.io/badge/plataforma-Linux%20(X11)-blue" alt="Linux X11">
  <img src="https://img.shields.io/badge/testado%20em-Zorin%20OS%2018.2%20%2F%20GNOME%2046-15a6f0" alt="Zorin OS 18.2">
  <img src="https://img.shields.io/badge/rust-Rust%20puro-orange" alt="Rust puro">
  <img src="https://img.shields.io/badge/licen%C3%A7a-GPL--3.0-green" alt="GPL-3.0">
</p>

</div>

> **Aviso:** Este é um **port comunitário não oficial para Linux**, baseado no projeto original para Windows 11 **[Smooth](https://github.com/fursonek/smooth)**, criado por **[@fursonek](https://github.com/fursonek)**. Todos os créditos pelo conceito original, design, física de molas, lógica central e identidade visual pertencem ao autor e contribuidores originais. Este repositório mantém `crates/core` e `crates/shapes` intactos, ajusta as molas de `crates/motion` para Linux e substitui a camada do Windows por um compositor e backend Linux em **Rust puro** (sem precisar instalar pacotes `-dev` em C).

---

## Prévias

<p align="center">
  <img src="docs/images/linux-bar-dark.png" width="100%" alt="Barra flutuante Smooth for Linux (tema escuro)">
</p>

<p align="center">
  <img src="docs/images/linux-home.png" width="48%" alt="Painel inicial com música, timer, stash, calendário e notificações">
  <img src="docs/images/linux-quick.png" width="48%" alt="Configurações rápidas com Wi-Fi, Bluetooth, áudio e brilho">
</p>

---

## Funcionalidades

- **Barra flutuante em ilhas de vidro (horizontal ou vertical):** posicione em **Embaixo, Em cima, Esquerda ou Direita**, organize ilhas nas zonas **Esquerda / Meio / Direita** ou layout **Clássico**, ative uma **faixa de vidro de ponta a ponta** atrás da barra e configure barras por monitor. Inclui apps (com **volume por app no scroll via PipeWire**, selo ao vivo de som/mudo, selos de mensagens não lidas/progresso, Lixeira arrastável e silenciar app no botão direito), status/relógio/clima/idioma do teclado/anéis de bateria Bluetooth, memória, CPU, **placa de vídeo (GPU)** (`nvidia-smi` / DRM), disco, rede, **áreas de trabalho virtuais** (EWMH), limites de IA (Claude Desktop, Claude Code, Codex, T3 Code, Orca e JSON/HTTPS próprio), GitHub, tempo de tela, papel de parede e **Mostrar área de trabalho** (`_NET_SHOWING_DESKTOP`).
- **Compositor em Rust puro (CPU + backend opcional GPU OpenGL ES / EGL):** scene graph com `tiny-skia` + `cosmic-text`, molas analíticas interrompíveis do `smooth-motion`, ampliação de ícones com mola, vidro ao vivo atrás das janelas via XComposite (instantâneo via MIT-SHM), vidro do papel de parede, sombras gaussianas de estúdio, apresentação MIT-SHM de 4 slots sincronizada à taxa do monitor (60–120 Hz) e **backend GPU opcional** (`Configurações → Aparência → Renderização`, sem headers `-dev` em C e fallback seguro para CPU).
- **Pílula central dinâmica e cartões de notificação:** mostra música tocando (MPRIS2 com capas locais/`https://`, **letras sincronizadas** via `lrclib.net`, controles ao apontar, barra de progresso e `SetPosition` exato) com onda sonora animada, timer/cronômetro, eventos do calendário com lembretes, notificações (na pílula ou em **cartões nos cantos da tela**, com entrega instantânea da `v0.7.1`), **alertas de janela chamando atenção** (como partida encontrada no Dota 2, com opção de notificar ou trazer para frente), HUD de volume geral e **volume por app no scroll**, microfone/câmera, downloads concluídos, avisos de Caps/Num Lock, códigos de login (2FA) efêmeros e prévia instantânea de capturas de tela (`Print` + XFixes).
- **Painel inicial, Calendário dedicado e Notas Rápidas em Markdown:** player de música com seek e letras, timer/cronômetro/foco, *stash* (área de transferência com QR Code para links e OCR opcional via `tesseract`), lista de tarefas, **Notas rápidas em Markdown/TXT** (salvas automaticamente em `~/.local/share/smooth/notes/` com editor dividido, checkboxes clicáveis, chips de formatação e busca no Iniciar), notificações e calendário (com segundo calendário lunar/islâmico/hebraico/persa e entrada rápida multilíngue).
- **Menu Iniciar e Busca (`Super` / `Super+S` / `Super+X` / `Ctrl+Esc`):** **pastas arrastáveis** no Iniciar, **lista A–Z** com categorias de apps, 3 tamanhos e 3 posições, apps `.desktop`, Flatpaks, jogos Steam (sem duplicação), arquivos recentes, calculadora (`5,000`, vírgula decimal e contas de data como `hoje + 90`), buscadores personalizados, atalhos web (`timer 10` / `temporizador 10`, `yt lo-fi`, `gh rust`), busca com aprendizado de hábito, páginas nativas de configurações do sistema e menu **Super+X** de ferramentas do sistema.
- **Histórico da área de transferência (`Super`+`V`):** monitoramento instantâneo por eventos (XFixes) para textos, links (com **QR Code**), cores (hex/rgb/hsl), arquivos e imagens (com OCR opcional via `tesseract`) via `xclip`, com limpeza rápida, retenção configurável e proteção automática contra senhas e códigos de login.
- **Alternador Alt+Tab (+ `Alt+\`` no mesmo app):** seleção visual de janelas com miniaturas (incluindo minimizadas), última linha centralizada, filtro por digitação, `Del`/`Ctrl+W` ou `×` ao apontar para fechar, opções por monitor ou junto à barra e troca imediata ao soltar `Alt` — sem travar jogos em tela cheia.
- **Configurações rápidas (`Super`+`A` / `Super+B` / `Super+Ctrl+V`):** Wi-Fi com atualização ativa (`nmcli`), Bluetooth sob demanda com **bateria dos dispositivos** (`bluetoothctl` / `UPower`), saídas de áudio e mixer real por app via PipeWire (`wpctl` / `pw-dump`), brilho (`xrandr`), blocos de Luz Noturna, Modo Escuro, VPN, Hotspot, Modo Avião e Silenciar Microfones, **ejeção segura de pendrives/discos** (`udisksctl`), conta-gotas, perfis de energia (`powerprofilesctl`), bandeja do sistema (StatusNotifierItem) e ações de sessão (incl. Hibernar). As **Configurações** contam com campo de busca, importar/exportar e recarregamento automático do `config.toml`.
- **Matching nativo de janelas e ícones no Linux:** inspirado no [PeppoDev/icon-matcher](https://github.com/PeppoDev/icon-matcher), casa janelas X11 com arquivos `.desktop` em 3 níveis (determinístico por `StartupWMClass`/`X-Flatpak`/Steam → executável/AppImage/`env` → heurística por pontuação), lê os layouts `tema/tamanho/categoria` e `tema/categoria/tamanho` (WhiteSur/Papirus), decodifica ícones de AppImage sem extensão e faz fallback direto via `_NET_WM_ICON` da janela X11.
- **Substituição segura da dock, barra superior, auto-ocultar e atalhos:** desativa `zorin-dash@zorinos.com`, `zorin-taskbar@zorinos.com`, `dash-to-dock`, `ubuntu-dock`, `dash-to-panel` e `dock-from-dash`, oculta a barra superior do GNOME com `smooth-hide-panel@smooth-linux`, reserva espaço real via EWMH `_NET_WM_STRUT_PARTIAL` em qualquer borda da tela, suporta auto-ocultar ao encostar na borda, boot ultrarrápido sem congelar a área de trabalho, lançamento instantâneo de apps Flatpak/Telegram e restauração garantida em saída, reboot ou falha.
- **40 idiomas, RTL e tema automático:** suporta **40 idiomas** (incluindo layout da direita para a esquerda em árabe e persa) com detecção automática, leitura dos layouts de teclado do GNOME e sincronização com tema claro/escuro, cor de destaque, formato de relógio, animações e papel de parede do GNOME/Zorin.

---

## Requisitos e Compatibilidade

- **Sessão:** **X11** (`echo $XDG_SESSION_TYPE` deve exibir `x11`). *Wayland ainda não é suportado.*
- **Testado em:** **Zorin OS 18.2** (base Ubuntu 24.04, GNOME Shell 46.0, X11).
- **Dependências de compilação:** apenas **Rust** (1.90+) e linker C (`build-essential` / `gcc`). Não precisa de headers `-dev` do GTK/X11/Cairo.
- **Ferramentas opcionais em execução** (geralmente já vêm instaladas no Ubuntu/Zorin/GNOME):

| Recurso | Ferramenta |
|---|---|
| Área de transferência | `xclip` |
| Volume, mixer por app e privacidade | `wpctl`, `pw-dump` (PipeWire) |
| Wi-Fi e rede | `nmcli` (NetworkManager) |
| Bluetooth | `bluetoothctl` (BlueZ) |
| Brilho de monitores externos | `xrandr` |
| Perfis de energia | `powerprofilesctl` |
| Ocultar/restaurar dock e ler tema | `gnome-extensions`, `gsettings` |
| Notificações | `dbus-monitor` |
| Backend GPU opcional | `libEGL.so.1` + `libGLESv2.so.2` em execução (Mesa/NVIDIA padrão) |
| Ejetar pendrives/discos | `udisksctl` (UDisks2) |
| OCR opcional em imagens | `tesseract` |
| Métricas da GPU | `nvidia-smi` / `/sys/class/drm` (`amdgpu` / `hwmon`) |

No Ubuntu / Zorin OS / Debian, instale o básico com:

```bash
sudo apt install -y build-essential git xclip
```

---

## Tutorial Passo a Passo

### 1. Instalar o Rust (caso ainda não tenha)

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

### 2. Clonar e Compilar

```bash
git clone https://github.com/viniciuscbb/smooth-linux.git
cd smooth-linux
cargo build --release
```

O binário final será gerado em `./target/release/smooth`.

### 3. Testar com Segurança (`--try`)

Executa o Smooth **ao lado** da sua dock atual, sem esconder nada e sem capturar atalhos globais:

```bash
./target/release/smooth --try
```

Para encerrar:

```bash
./target/release/smooth --quit
```

### 4. Instalar como Barra Nativa do Sistema

Copia o binário de forma atômica para `~/.local/bin/smooth` e cria o atalho no menu (`~/.local/share/applications/smooth.desktop`):

```bash
./target/release/smooth --install
```

Inicie em segundo plano **substituindo a dock atual do Zorin/GNOME**:

```bash
nohup ~/.local/bin/smooth >/dev/null 2>&1 & disown
```

> Certifique-se de que `~/.local/bin` está no seu `PATH`, ou chame sempre pelo caminho completo `~/.local/bin/smooth`.

### 5. Iniciar Automaticamente ao Ligar o PC

Clique com o botão direito na barra → **Configurações → Geral** → ative **Iniciar com o sistema**.  
Isso cria o arquivo `~/.config/autostart/smooth.desktop`.

### 6. Comandos da CLI

| Comando | Descrição |
|---|---|
| `smooth` | Inicia substituindo a dock (ou abre Configurações se já estiver rodando) |
| `smooth --try` | Modo de teste ao lado da dock atual (sem esconder nada nem capturar teclas) |
| `smooth --install` | Instala em `~/.local/bin/smooth` + atalho no menu de apps |
| `smooth --quit` | Encerra a instância atual e restaura a dock do sistema |
| `smooth --restore` | Restaura manualmente as extensões de dock desativadas |
| `smooth --uninstall` | Restaura a dock e remove binário, atalho e autostart |
| `smooth --render <view> <out.png>` | Renderiza uma tela offline (ex.: `bar`, `home`, `start`, `quick`, `clips`) |
| `smooth --version` | Mostra a versão |

### 7. Restaurar a Dock Original / Desinstalar

```bash
# Fechar o Smooth e trazer a dock do Zorin/GNOME de volta imediatamente
~/.local/bin/smooth --quit

# Fallback manual se precisar
~/.local/bin/smooth --restore
# ou diretamente:
gnome-extensions enable zorin-dash@zorinos.com
gnome-extensions enable zorin-taskbar@zorinos.com

# Desinstalar completamente
~/.local/bin/smooth --uninstall
```

---

## Atalhos de Teclado

| Atalho | Ação |
|---|---|
| <kbd>Super</kbd> / <kbd>Super</kbd>+<kbd>S</kbd> / <kbd>Ctrl</kbd>+<kbd>Esc</kbd> | Abrir Iniciar e Busca |
| <kbd>Super</kbd>+<kbd>1</kbd>…<kbd>9</kbd> | Focar/abrir app da barra (+<kbd>Shift</kbd> para nova janela) |
| <kbd>Super</kbd>+<kbd>A</kbd> | Abrir Configurações Rápidas |
| <kbd>Super</kbd>+<kbd>N</kbd> | Abrir Notificações |
| <kbd>Super</kbd>+<kbd>B</kbd> | Focar ícones da bandeja nas Configurações Rápidas |
| <kbd>Super</kbd>+<kbd>V</kbd> | Abrir Histórico da Área de Transferência |
| <kbd>Super</kbd>+<kbd>Ctrl</kbd>+<kbd>V</kbd> | Abrir Som e mixer por app (PipeWire) |
| <kbd>Alt</kbd>+<kbd>Tab</kbd> | Abrir alternador de janelas (digite para filtrar, <kbd>Del</kbd> fecha) |
| Teclas de volume | Mostrar HUD de volume na pílula central |
| <kbd>Print</kbd> | Captura de tela aparece direto na pílula central |
| Clique do meio no app | Nova janela (ou fechar app, se ativado nas Configurações) |
| Botão direito na barra / ícone | Menu de contexto |

Cada atalho pode ser ativado/desativado nas **Configurações**.

---

## Arquitetura

| Crate | Função | Status |
|---|---|---|
| [`crates/motion`](crates/motion) | Física de molas analíticas interrompíveis | Ajustada para Linux |
| [`crates/shapes`](crates/shapes) | Cores, paleta a partir do papel de parede e geometria | Mantido do original |
| [`crates/core`](crates/core) | Lógica pura (layout, busca, tarefas, config, i18n, feeds) | Mantido do original |
| [`crates/compose`](crates/compose) | Scene graph, cache de vidro/sombra, `tiny-skia` + `cosmic-text`, ícones vetoriais | Reescrito para Linux (Rust puro) |
| [`crates/platform`](crates/platform) | Janelas X11, MPRIS2, PipeWire, NetworkManager, BlueZ, matcher de apps/ícones, controle da dock | Reescrito para Linux |
| [`crates/shell`](crates/shell) | Janela ARGB32 X11, XShape *click-through*, loop de eventos, views e IPC | Portado para Linux |

As configurações e dados do usuário ficam em `~/.local/share/smooth/` (pode ser alterado via `SMOOTH_HOME`).

### Rodar Testes e Diagnóstico

```bash
cargo test --workspace
cargo run --profile fast -p smooth-platform --example probe -- all
```

---

## Limitações Conhecidas

- **Somente X11:** sessões Wayland ainda não são suportadas.
- **Auto-atualização desativada no Linux:** para atualizar, faça `git pull` e rode `cargo build --release && ./target/release/smooth --install`.
- **Renderização em software:** embora muito otimizada com *dirty-rect* e cache de vidro/máscara (~1,15 ms por frame em cache), animações rápidas em tela cheia podem consumir um pouco mais de CPU do que um compositor GPU nativo.

---

## Créditos

- **Projeto original:** **[Smooth](https://github.com/fursonek/smooth)** criado por **[@fursonek](https://github.com/fursonek)** e contribuidores. Este port para Linux só existe graças ao excelente design, motor de molas e arquitetura em crates do projeto original.
- **Inspiração para matching de janelas/ícones no Linux:** **[icon-matcher](https://github.com/PeppoDev/icon-matcher)** por **[@PeppoDev](https://github.com/PeppoDev)** — inspirou a estratégia determinística + heurística por `WM_CLASS`/título e compatibilidade com `icons-matched/`.
- **Dados de clima:** [Open-Meteo](https://open-meteo.com) (CC BY 4.0).
- **Stack Linux:** `tiny-skia`, `cosmic-text`, `resvg`, `image`, `x11rb`, `zbus`, `ureq`, `rusqlite`.

---

## Licença

Assim como o projeto original, o Smooth for Linux é software livre sob a **[GNU GPL v3.0](LICENSE)**.  
Os crates `motion`, `shapes` e `compose` possuem licença dupla MIT ou Apache 2.0.

Smooth for Linux é um projeto comunitário independente e não possui afiliação ou endosso da Microsoft, Zorin OS ou GNOME Project.
