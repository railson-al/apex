# Asaf para macOS (SwiftUI) — planejado

O app macOS será uma UI SwiftUI nativa que conversa com o mesmo daemon `asafd`:

1. Empacotar `asafd` dentro do bundle (`Contents/MacOS/asafd`) e iniciá-lo se o socket não responder.
2. Conectar em `~/Library/Application Support/asaf/asafd.sock` (ou `ASAF_SOCKET`) via `NWConnection`/`FileHandle`.
3. Trocar mensagens JSON-RPC 2.0 delimitadas por `\n` (ver `crates/asaf-protocol/src/lib.rs`).
4. Espelhar os tipos do protocolo como `Codable` (os nomes de campo são `snake_case`).
5. Assinar as notificações `thread.event` e `thread.state` para o streaming do chat.

Nenhuma lógica de negócio deve ser reimplementada em Swift.
