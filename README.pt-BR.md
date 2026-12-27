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

- **Barra flutuante em ilhas de vidro:** apps, status/relógio/clima, memória, CPU, disco, rede, limites de IA (app desktop do Claude, Claude Code, Codex, T3 Code e JSON/HTTPS próprio), atividade do GitHub, tempo de tela, papel de parede e botão **Mostrar área de trabalho** no canto da barra (via EWMH `_NET_SHOWING_DESKTOP`). Arraste ilhas e apps para reorganizar, zoom estilo dock ao passar o mouse e miniaturas ao vivo das janelas (XComposite).
- **Compositor em Rust puro com MIT-SHM e vidro de estúdio:** scene graph com `tiny-skia` + `cosmic-text`, molas analíticas interrompíveis e com atraso do `smooth-motion`, lente de ampliação dos ícones com mola suave, faixas de rolagem alinhadas ao pixel com fade suave nas bordas, papel de parede saturado com sombras duplas gaussianas em repouso, transferência zero-copy via **MIT-SHM** no X11, *dirty-rect* e 60 FPS fluidos.
- **Pílula central dinâmica:** mostra música tocando (MPRIS2 com capas locais e `https://` em cache, `SetPosition` exato e clique na capa/título para abrir o player) com onda sonora animada, timer, próximos eventos do calendário e compromissos próprios, notificações, volume, indicador de microfone/câmera, códigos de login (2FA) efêmeros (nunca salvos em disco a menos que fixados) e prévia instantânea de capturas de tela (`Print` + XFixes). Clique nela para abrir o **Painel Inicial**.
- **Painel inicial:** player de música com seek, timer/modo foco, *stash* (área de transferência e arquivos arrastáveis), lista de tarefas, notificações (monitoradas sob demanda apenas quando ativadas) e calendário com entrada rápida multilíngue ("dentista amanhã 15h").
- **Menu Iniciar e Busca (`Super` / `Super+S` / `Ctrl+Esc`):** apps `.desktop`, Flatpaks, jogos Steam (sem duplicação), arquivos recentes, calculadora com suporte a `5,000` e vírgula decimal, atalhos web (`timer 10` / `temporizador 10`, `yt lo-fi`, `gh rust`), busca tolerante a acentos, páginas nativas de configurações do sistema (`gnome-control-center`, `zorin-appearance`, `gnome-system-monitor`, `baobab`, `update-manager`) e menu de contexto (botão direito) para fixar/abrir/mostrar pasta/desinstalar.
- **Histórico da área de transferência (`Super`+`V`):** monitoramento instantâneo por eventos (XFixes, 0% de CPU em repouso) para textos, links, cores, arquivos e miniaturas de imagens via `xclip`, com botão **Limpar tudo** e ações rápidas de copiar/manter/excluir na linha selecionada, ignorando gerenciadores de senhas e não persistindo códigos de login em disco.
- **Alternador Alt+Tab:** seleção visual de janelas com miniaturas (incluindo janelas minimizadas), última linha centralizada, filtro por digitação, setas, `Del` para fechar sem deixar lacunas e troca imediata ao soltar `Alt` — funciona também sobre jogos em tela cheia conforme suas configurações de atalhos.
- **Configurações rápidas (`Super`+`A` / `Super+B` / `Super+Ctrl+V`):** Wi-Fi com botão de atualizar redes (`nmcli`), Bluetooth sob demanda (`bluetoothctl`), saída de áudio e mixer real de volume/mudo por aplicativo via PipeWire (`wpctl` / `pw-dump`), brilho (`xrandr`), alternância direta da Luz Noturna, seletor de cores com cursor em cruz e cancelamento com `Esc`, modo de energia em thread separada (`powerprofilesctl`), bandeja do sistema (StatusNotifierItem com decodificação de `IconPixmap`) e ações de sessão. As Configurações permanecem abertas ao lado de outras janelas.
- **Matching nativo de janelas e ícones no Linux:** inspirado no [PeppoDev/icon-matcher](https://github.com/PeppoDev/icon-matcher), casa janelas X11 com arquivos `.desktop` em 3 níveis (determinístico por `StartupWMClass`/`X-Flatpak`/Steam → executável/AppImage/`env` → heurística por pontuação), lê os layouts `tema/tamanho/categoria` e `tema/categoria/tamanho` (WhiteSur/Papirus), decodifica ícones de AppImage sem extensão e faz fallback direto via `_NET_WM_ICON` da janela X11.
- **Substituição segura da dock, barra superior, auto-ocultar e atalhos:** desativa `zorin-dash@zorinos.com`, `zorin-taskbar@zorinos.com`, `dash-to-dock`, `ubuntu-dock`, `dash-to-panel` e `dock-from-dash`, instala uma mini-extensão companheira (`smooth-hide-panel@smooth-linux`) para ocultar a barra superior nativa do GNOME enquanto o Smooth roda, reserva espaço real na área de trabalho via janela dock EWMH (`_NET_WM_STRUT_PARTIAL`) para que janelas maximizadas terminem exatamente acima da barra do Smooth, suporta revelar ao encostar na borda nos modos *Quando atrapalha* / *Sempre*, e faz backup dos atalhos conflitantes do GNOME em `~/.local/share/smooth/keys.json`. O vigia (`--guard` / `--watch`) e `--restore` devolvem tudo automaticamente ao sair ou em caso de falha.
- **16 idiomas e tema automático:** suporta **16 idiomas** (`Português`, `English`, `Español`, `Français`, `Deutsch`, `Italiano`, `Polski`, `Čeština`, `Magyar`, `Tiếng Việt`, `Türkçe`, `Русский`, `日本語`, `简体中文`, `繁體中文`, `한국어`) com detecção automática de idioma, leitura dos layouts de teclado do GNOME para datas/temporizadores multilíngues e sincronização com tema claro/escuro, cor de destaque, formato de relógio, animações e papel de parede do GNOME/Zorin.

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
