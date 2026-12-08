# MQTCorgi

* **Author:** M3rc1G4bs
* **Date:** 2026-12-08

## Overview

O **MQTCorgi** é um cliente MQTT desktop em Rust puro (`egui`/`eframe` + `glow`, `rumqttc` e `tokio`), empacotado como um único executável (`.exe`) standalone para Windows. Ele adota por padrão o tema dark com a identidade visual do mascote corgi em tons pastéis e uma camada de tema isolada para futura expansão.

Na v1, o aplicativo resolve dois objetivos práticos: gerenciar múltiplos perfis de conexão MQTT salvos (com uma conexão ativa por vez sobre TCP simples) para enviar e receber payloads arbitrários de forma agnóstica ao conteúdo, e gravar as mensagens de um tópico específico em um arquivo JSON para reproduzi-las posteriormente no mesmo tópico com os intervalos temporais originais, permitindo testar integrações de leitores RFID sem reativar o hardware físico.

## Analysis

A revisão paralela identificou riscos técnicos e pontos cegos críticos na arquitetura proposta:

### 1. Acoplamento `egui`/`eframe`, `tokio` e `rumqttc`
* **Tempestades de repaint vs. UI congelada:** O `eframe` roda em modo imediato na thread principal e entra em repouso quando ocioso. Sem `egui::Context::request_repaint()`, mensagens novas não aparecem até o usuário mover o mouse; por outro lado, rajadas de 50 a 200+ leituras RFID/segundo chamando `request_repaint()` por pacote saturam CPU/GPU. A mitigação é agrupar repaints por flag de alteração ou `request_repaint_after` (16–33 ms) e usar rolagem virtualizada (`egui::ScrollArea::show_rows`) com ring buffer limitado para exibição, mantendo o gravador sem descarte.
* **Loop de reconexão e limite de pacote do `rumqttc`:** Em `rumqttc`, todo I/O depende de `eventloop.poll().await` contínuo. Em desconexões, `poll()` retorna `Err` imediatamente e causa busy-loop se não houver backoff explícito. Além disso, o padrão `max_packet_size` de `10 * 1024` bytes derruba conexões com payloads de lote RFID maiores; esse limite deve ser elevado para 10 MB.
* **Contaminação de tempo pela UI:** Timestamps de gravação e agendamento de replay devem rodar inteiramente no backend `tokio` com `std::time::Instant` monotônico, nunca em `egui::App::update()` (sujeito a vsync ou throttling de janela minimizada) e nunca via `SystemTime::now()`.

### 2. Resolução de timer no Windows e drift acumulado no replay
* O tick padrão do timer do Windows é ~15,625 ms (64 Hz), fazendo chamadas sequenciais `sleep(delta)` acumularem atraso e jitter de agendamento + latência de `publish().await` ao longo de uma rajada.
* A mitigação combina três medidas: armazenar o deslocamento cumulativo `offset_us` a partir da primeira mensagem no JSON, agendar cada envio por deadline absoluto (`tokio::time::sleep_until(replay_start + offset)`), e ativar um guard RAII com `timeBeginPeriod(1)`/`timeEndPeriod(1)` do Windows **apenas enquanto um replay estiver em execução**, além de dimensionar o canal interno do cliente `rumqttc` (1024 mensagens) e exibir aviso se o drift real ultrapassar o limite configurado.

### 3. Codificação JSON fiel e agnóstica a payload
* Payloads MQTT são `Vec<u8>` arbitrários. Fazer parse para objeto JSON altera ordem de chaves, espaços e formatação numérica; converter com `from_utf8_lossy` corrompe bytes binários.
* O esquema versionado (`schema_version: 1`) discrimina por mensagem: `"payload_encoding": "utf8"` (armazenando a string UTF-8 literal sem re-parse) ou `"payload_encoding": "base64"` para bytes não-UTF-8, preservando `topic`, `qos`, `retain` e `offset_us`.

### 4. Pontos cegos operacionais e empacotamento no Windows
* **Silêncio inicial na gravação:** Ancorar `t = 0` no clique de "Gravar" captura vários segundos vazios enquanto o operador caminha até o leitor RFID. Ancorar `t = 0` na **primeira mensagem recebida** elimina o atraso morto na reprodução.
* **Auto-eco (self-echo):** Reproduzir mensagens em um tópico em que o cliente está inscrito gera eco imediato de volta na tela e criaria loop infinito se a gravação estivesse ativa. A UI deve bloquear gravação simultânea com replay no mesmo tópico/conexão e diferenciar visualmente mensagens enviadas pelo replay das mensagens recebidas.
* **Credenciais e empacotamento standalone:** Metadados de conexão ficam em `%APPDATA%\MQTCorgi\profiles.json` e senhas opcionais no Windows Credential Manager (`keyring`), com opção de não salvar senha. Assets do corgi e fontes são embutidos via `include_bytes!`, diálogos nativos usam `rfd`, o backend gráfico é `eframe` com `glow` (OpenGL), e o binário de release usa `#![windows_subsystem = "windows"]`.

### 5. Contradições inventivas e Resultado Final Ideal (IFR)

| Contradição | Tensão | Transformação |
| --- | --- | --- |
| Fidelidade byte-a-byte vs. JSON legível | Bytes brutos não podem ser alterados, mas o arquivo precisa ser inspecionável. | **Qualidade local:** `"utf8"` literal por mensagem quando válido e `"base64"` quando binário. |
| Precisão temporal vs. atraso humano | Clicar em gravar antes de acionar o leitor gera segundos vazios no início. | **Ação prévia:** Ancorar `offset_us = 0` na primeira mensagem recebida (tempo de espera prévio apenas como metadado opcional). |
| Precisão de 1 ms vs. consumo em repouso | `timeBeginPeriod(1)` global gasta bateria; 15,6 ms degrada rajadas rápidas. | **Dinamismo (RAII):** Elevar resolução para 1 ms apenas durante a task ativa de replay com `sleep_until`. |
| Verificação ao vivo vs. confusão de eco | Ver mensagens trafegando no tópico sem misturar ou regravar o próprio replay. | **Separação de estado:** Bloquear gravação durante replay no mesmo tópico/conexão e diferenciar origem na UI. |

**Resultado Final Ideal (IFR):** Um único `.exe` para Windows em que o usuário conecta a um broker salvo, clica em **Gravar** em um tópico, aciona o leitor RFID físico uma única vez e clica em **Parar** — gerando um `.json` portátil que reproduz sob demanda os mesmos payloads byte a byte e os mesmos intervalos temporais sem depender do hardware.

## Goals vs. Non-Goals

* **In-Scope Goals (v1):**
  * Arquitetura em 3 camadas em Rust puro (`core` independente de UI com ator MQTT, gravador, reprodutor e codec JSON; camada `theme` isolada; camada `ui` em `eframe`/`egui` com backend `glow`).
  * Múltiplos perfis de conexão salvos em `%APPDATA%\MQTCorgi\profiles.json` com **1 conexão ativa por vez** sobre TCP simples (`mqtt://`, MQTT 3.1.1), com nome, host, porta, Client ID, Clean Session, Keep Alive e usuário/senha opcional armazenada no Windows Credential Manager (`keyring`).
  * Operações MQTT 3.1.1 essenciais: conectar/desconectar com indicador de status, assinar/cancelar inscrição em tópicos (QoS 0/1/2), visualizador virtualizado de mensagens com coalescência de repaint e ring buffer limitado, e publicador manual (tópico, payload, QoS, retain).
  * Gravador de tópico para arquivo `.json` versionado (`schema_version: 1`) com escrita atômica via diálogo nativo do Windows (`rfd`), capturando tópico concreto (`utf8`/`base64` literal), QoS, `retain` e `offset_us` monotônico ancorado na primeira mensagem; desconexão durante a gravação interrompe a captura mantendo as mensagens já gravadas disponíveis para salvar.
  * Reprodutor de alta precisão: carregar `.json`, exibir resumo (contagem de mensagens, duração total, tópico de origem), campo opcional de tópico de destino pré-preenchido com o tópico gravado, Play/Stop com barra de progresso (`msg X / Y`, tempo decorrido/total), `sleep_until` + `timeBeginPeriod(1)` com escopo RAII de replay, bloqueio de gravação simultânea com replay e aborto imediato com erro em caso de desconexão.
  * Identidade visual dark do MQTCorgi em tons pastéis e mascote corgi embutidos em um único `.exe` para Windows (`include_bytes!`, `#![windows_subsystem = "windows"]`).

* **Out-of-Scope Non-Goals (v1):**
  * TLS (`mqtts://`), mTLS e geração/gestão de certificados.
  * Múltiplas conexões ativas simultâneas em paralelo.
  * Recursos exclusivos do MQTT 5.0 (user properties, topic aliases, reason strings).
  * WebSockets (`ws://`/`wss://`).
  * Scripts em payloads, decodificadores de domínio (Protobuf/Avro/Sparkplug) ou reescrita automática de timestamps internos do payload.
  * Multiplicador de velocidade de replay, loop automático ou editor de gravações dentro do app.
  * Modo claro, editor de temas, internacionalização (i18n), gráficos, comparadores (diff) ou múltiplas janelas/abas simultâneas.

## Alternatives Weighed

* **Electron / Stack Web (estilo MQTTX):** Rejected by author: restrição explícita para evitar o overhead de runtime e memória do Electron e entregar um executável standalone em Rust puro para Windows.
* **Tauri / WebView2:** Rejected by author: depende de frontend web/WebView2 em vez de UI em Rust puro.
* **`iced` + `rumqttc` + `tokio`:** Rejected by author: escolha por `egui` (`eframe`) pela agilidade na construção de painéis técnicos de inspeção MQTT, mesmo com a ergonomia nativa de temas do `iced`.
* **`slint` + `rumqttc` + `tokio`:** Rejected by author: preferência por manter 100% do projeto em Rust com `egui` (`eframe`), evitando DSL externa (`.slint`) e questões de licenciamento.
* **Múltiplas conexões ativas simultâneas na v1:** Rejected by author: escolha por múltiplos perfis salvos com 1 conexão ativa por vez para manter o estado da aplicação e a concorrência simples na v1.
* **TLS (`mqtts://`) na v1:** Rejected by author: os brokers atuais de laboratório/teste operam sobre TCP simples na porta 1883; suporte a TLS adiado para pós-v1.
* **Backend gráfico `wgpu` (DX12) no `eframe`:** Rejected by author: escolha por `glow` (OpenGL) para reduzir o tamanho do `.exe` e acelerar a compilação no Windows.

## Key Decisions & Staging for Next Steps

* **Plataforma e empacotamento:** Exclusivamente Windows como `.exe` standalone em Rust puro, `#![windows_subsystem = "windows"]`, assets do corgi e fontes via `include_bytes!`, diálogos nativos via `rfd`.
* **Stack técnica:** `egui` (`eframe` com `glow`) + `rumqttc` + `tokio`.
* **Conexões e credenciais:** Múltiplos perfis salvos em `%APPDATA%\MQTCorgi\profiles.json`, 1 conexão ativa por vez, TCP simples (`mqtt://`, MQTT 3.1.1), senhas opcionais no Windows Credential Manager (`keyring`).
* **Fidelidade de rede e UI:** `max_packet_size` de 10 MB no `rumqttc`, backoff explícito em reconexões, canal interno de 1024 mensagens, coalescência de repaint (`request_repaint_after` 16–33 ms) e rolagem virtualizada com ring buffer limitado.
* **Gravação e replay agnósticos a payload:** Esquema JSON `schema_version: 1` com `"utf8"` literal ou `"base64"`, `offset_us` monotônico (`Instant`) ancorado na primeira mensagem recebida (`t = 0`), replay via `sleep_until` + guard RAII `timeBeginPeriod(1)`, tópico de destino opcional pré-preenchido com o tópico gravado, bloqueio de gravação simultânea com replay e tratamento explícito de queda de conexão (parar mantendo captura na gravação; abortar com erro no replay).
* **Identidade visual:** Tema dark padrão com paleta pastel do corgi na v1 e camada `theme` isolada para futura expansão.
