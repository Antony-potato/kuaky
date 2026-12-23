# Cambiar de agente en el mismo chat

En la caja de mensaje, el nombre del agente es un menú: al elegir otro, el chat
sigue con él. Conserva pestaña, título, carpeta, rama y lugar en el mapa.

## Cómo funciona

- Cada agente tiene su propia sesión ACP. kuaky recuerda hasta qué turno conoce
  cada uno (`Known` en `crates/kuaky/src/chat_thread.rs`).
- El siguiente mensaje lleva delante, en un bloque aparte que no se muestra en
  el chat, solo lo que ese agente no ha visto: plan, archivos cambiados,
  mensajes, comandos (con el final de la salida si fallaron) y ediciones.
- Tope: 60,000 caracteres (unos 15 mil tokens), de lo más nuevo a lo más viejo,
  más el primer pedido. Lo demás se consulta con la herramienta `read_thread`.
- Si el agente ya había participado, retoma su sesión original (`session/load`).
  Si ya no existe, abre otra y recibe el hilo desde el principio.
- No se pasa: razonamiento interno, imágenes ni la salida de comandos que salieron bien.

## Decisiones

- **Mientras trabaja,** el cambio espera a que termine el turno. Lo que quede en
  cola va para el agente nuevo.
- **Si el nuevo no arranca,** el chat sigue con el anterior: su proceso no se
  cierra hasta que el otro responde. Lo que quedó en cola sale antes del próximo mensaje.
- **Al cambiar se cierra el agente anterior,** con los subagentes que siguieran corriendo; el chat dice cuántos.
- **Si un agente tarda demasiado en retomar su sesión,** no se abandona: queda el error y se puede reintentar.
- **Los textos de más de 256 KB** (archivos o salidas) no se guardan en el hilo; queda el nombre del archivo.
- **El hilo se guarda solo tras el primer cambio** (`<config>/kuaky/threads/<uid>.json`).
  Un chat con un solo agente funciona como antes: su historial lo repite el agente.
- **Un comando `/`** tiene que abrir el mensaje, así que el contexto espera al siguiente.

## Pendiente

- Sesiones en terminal: el cambio es solo para chats.
- Si continúas la misma sesión fuera de kuaky (p. ej. `claude --resume`), lo que
  hagas ahí no aparece en el hilo guardado.
- Los archivos de `threads/` no se borran al archivar la línea.

Para probarlo sin agentes reales: `KUAKY_DEMO_CHAT=switch KUAKY_DEMO_ALLOW=1
KUAKY_SCREENSHOT=/tmp/a.png cargo run --features screenshot -- <carpeta>`.
`KUAKY_MOCK_LOG` guarda lo que recibe cada agente y `KUAKY_MOCK_FAIL=codex` simula que no arranca
(`KUAKY_MOCK_SLOW`: que tarda; `KUAKY_MOCK_LOST=1`: que perdió su sesión). `KUAKY_DEMO_STEPS`, `KUAKY_DEMO_UID` y
`KUAKY_DEMO_RESUME` cambian los pasos o reabren un chat.
