# OpenCode Manager — extensão Zed

Extensão de **Agent Server** para o Zed que executa o [OpenCode](https://opencode.ai) via
**Agent Client Protocol (ACP)** — no mesmo estilo das extensões de Codex, Claude Code e Gemini —
e adiciona **comandos internos de gerenciamento de sessões e consumo de tokens**, respondidos
pelo proxy **sem gastar tokens**.

## Como funciona

```
┌─────────┐  ACP (stdio)  ┌────────────────────┐  ACP (stdio)  ┌──────────────┐
│   Zed   │◄─────────────►│  opencode-manager  │◄─────────────►│ opencode acp │
└─────────┘               │   (proxy Rust)     │               └──────────────┘
                          │  /usage /sessions  │
                          │  menu "/" + card   │
                          └────────────────────┘
```

O Zed inicia o `opencode-manager`, que por sua vez inicia o `opencode acp` e repassa o
protocolo bidirecionalmente. O proxy também:

- **Anuncia os comandos internos** no menu "/" do editor (mesclando com os comandos
  nativos do OpenCode na notificação `available_commands_update`);
- **Mostra um card de resumo** (consumo dos últimos 7 dias) quando uma thread nova é aberta;
- **Intercepta comandos internos**: quando o usuário digita um comando interno no painel,
  o proxy responde na hora (consultando o CLI local do OpenCode) e não repassa o prompt.

## Comandos internos (gratuitos)

Os comandos aparecem no **menu "/"** do editor do painel de agente (anunciados via
`available_commands_update` do ACP) e também funcionam digitados diretamente:

| Comando | Efeito |
|---|---|
| `/usage` | Consumo dos últimos 7 dias: sessões, prompts, tokens por modelo, custo |
| `/usage hoje` | Consumo de hoje |
| `/usage 30` | Consumo dos últimos 30 dias |
| `/usage all` | Consumo de todo o histórico |
| `/sessions` | **Menu visual** das sessões do projeto — escolha clicável no painel |
| `/sessions rm` | Menu para **apagar** uma sessão (remoção real, sem confirmação extra) |
| `/mode` | Lista os modos disponíveis (build, plan, agentes do projeto) e o atual |
| `/mode plan` | Troca o modo da sessão atual (sem gastar tokens) |
| `/mode build` | Volta ao modo build |
| `/oc-help` | Ajuda dos comandos |

### Gerenciamento visual de sessões

Três caminhos complementares:

- **`/sessions` no chat** — menu nativo do Zed (elicitation form) com as sessões recentes clicáveis; `/sessions rm` apaga a escolhida.
- **Seletor de threads** (`ctrl+tab`) — troca rápida entre as threads abertas recentemente.
- **Threads Sidebar** (`ctrl+alt+j`) — todas as threads do projeto; o botão **Import Threads** no Thread History (`ctrl+g` / ícone de relógio) importa as sessões do OpenCode (via ACP `session/list`, que o proxy repassa). Na sidebar e no histórico: clicar restaura, `shift+backspace` arquiva, ícone de lixo apaga — igual aos plugins do Codex e Claude Code.

Os números do `/usage` e do card de boas-vindas são **do projeto aberto no editor**
(o proxy consulta o CLI com `--project="."` a partir do diretório da thread), não do
total global da máquina. O relatório inclui uma linha de **atividade diária** com
mini-barras de steps por dia, dias ativos e sequência (streak).

O `/mode` troca o **agente primário** da sessão (build, plan e agentes customizados
do projeto) pelo serviço local do OpenCode — o mesmo mecanismo do dropdown de modos
do painel do Zed; a troca aparece na hora no editor. Para retomar sessões antigas,
use a **Threads Sidebar** (`ctrl+alt+j`) e o **Thread History** (ícone de relógio ou
`ctrl+g`) do Zed.

Ao abrir uma **thread nova**, o painel mostra um card de resumo com o consumo dos
últimos 7 dias do projeto (também sem gastar tokens).

Qualquer outra mensagem é repassada normalmente ao OpenCode.

## Estrutura

```
├── extension.toml        # manifest do Agent Server (targets por plataforma)
├── icons/opencode.svg    # ícone
└── agent/                # crate Rust do proxy (compilado separadamente)
    ├── Cargo.toml
    └── src/
        ├── main.rs       # proxy stdio: repassa ACP e intercepta comandos
        ├── acp.rs        # helpers de mensagens ACP v1
        ├── commands.rs   # reconhecimento dos comandos internos
        ├── discover.rs   # localização do binário opencode
        ├── opencode.rs   # chamadas ao CLI/serviço (stats, sessões, modos)
        ├── report.rs     # relatórios em Markdown
        └── tokens.rs     # formatação de números
```

> O `Cargo.toml` fica dentro de `agent/` de propósito: se estivesse na raiz, o Zed tentaria
> compilar a pasta como uma extensão Rust (`zed_extension_api`) e falharia.

## Desenvolvimento

1. Build do proxy:
   ```bash
   cd agent && cargo build --release
   ```
2. Empacote o binário e sirva localmente (o `extension.toml` de dev aponta para
   `http://localhost:8765`):
   ```bash
   mkdir -p dist && cp agent/target/release/opencode-manager dist/
   tar -czf dist/opencode-manager-linux-x64.tar.gz -C dist opencode-manager
   cd dist && python3 -m http.server 8765
   ```
3. No Zed: abra a pasta da extensão e instale como **dev extension**
   (`zed: install dev extension` no Command Palette).
4. Abra o Agent Panel e selecione **OpenCode Manager**.

### Instalação manual (Zed Windows + projeto em WSL2)

O comando `zed: install dev extension` falha quando a pasta da extensão está dentro do WSL
(o Zed tenta criar um *junction* NTFS para `\\wsl.localhost\...`, o que o Windows não permite).
Alternativa que funciona: **copie a extensão para o diretório `extensions/installed/` do Zed** —
o Zed indexa `extension.toml` dali na inicialização, sem junction:

```powershell
# No PowerShell do Windows:
$src = "\\wsl.localhost\Ubuntu-24.04\home\magno\bull\extensions\zed\opencode"
$dst = "$env:LOCALAPPDATA\Zed\extensions\installed\opencode-manager"
New-Item -ItemType Directory -Force $dst | Out-Null
Copy-Item "$src\extension.toml" $dst
Copy-Item "$src\icons" $dst -Recurse -Force
```

Reinicie o Zed e a extensão aparece na página de Extensions. O binário do proxy é baixado
sozinho do GitHub Release da plataforma em uso (com verificação de sha256).

### Descoberta do binário do OpenCode

O proxy procura, nesta ordem: `OPENCODE_MANAGER_BIN` → `~/.opencode/bin/opencode` → `opencode` no `PATH`.

### Publicação

Troque os `archive` do `extension.toml` pelas URLs do seu GitHub Release (com `sha256`)
e envie um PR ao [zed-industries/extensions](https://github.com/zed-industries/extensions) —
mesmo processo da extensão oficial do OpenCode.
