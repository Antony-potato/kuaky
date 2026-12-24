<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/portada-es-oscuro.webp">
  <img src="./docs/capturas/portada-es-claro.webp" width="100%" alt="kuaky. Tus agentes trabajan. Si te necesitan, kuack.">
</picture>
</p>

<p align="center">
  <a href="https://github.com/Antony-potato/kuaky/releases/latest"><strong>Descargar</strong></a> &nbsp;&nbsp;
  <a href="#instalar">Instalar</a> &nbsp;&nbsp;
  <a href="./CONTRIBUTING.md">Contribuir</a> &nbsp;&nbsp;
  <a href="./README.en.md">English</a>
</p>

kuaky es una app de escritorio para trabajar con tus agentes de código. Junta en una ventana las conversaciones, el proyecto y git, y te avisa cuando un agente te necesita.

Funciona con Claude Code, Codex, Gemini CLI, OpenCode y Antigravity. Usa los que ya tienes en tu computadora, con tu propio plan: no vende tokens ni te pide API keys. Está hecha en Rust con [GPUI](https://github.com/zed-industries/zed) y [GPUI Kit](https://gpui-kit.com/), así que abre rápido y consume poco.

## Qué puedes hacer

El proyecto, las respuestas y los números de las capturas son inventados.

### Hablar con cada agente

Ves qué leyó, qué cambió y qué quiere correr. Le das permiso con un botón, y cada edición llega con su diff para que decidas qué se queda.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/chat-oscuro.webp">
  <img src="./docs/capturas/chat-claro.webp" width="100%" alt="Un chat con Claude Code que cambió dos archivos y pide permiso para correr las pruebas. A la izquierda, otras dos sesiones: una trabajando y otra terminada.">
</picture>

### Saber cuánto llevas

El inicio suma los tokens de todos tus agentes y proyectos, y calcula cuánto habrían costado por API. También ves cuánto te queda del límite de tu plan.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/usage-oscuro.webp">
  <img src="./docs/capturas/usage-claro.webp" width="100%" alt="El inicio de kuaky con los tokens, las sesiones, el tiempo y el costo equivalente de los últimos 30 días.">
</picture>

### Ubicar en qué quedó cada cosa

El mapa junta las sesiones por objetivo: qué ya está, qué sigue y quién te espera. Desde ahí le pasas el trabajo a otro agente para que lo revise, lo pruebe o lo continúe.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/map-oscuro.webp">
  <img src="./docs/capturas/map-claro.webp" width="100%" alt="El mapa del proyecto: cinco objetivos dibujados como líneas de metro, con sus pasos y el agente que trabaja en cada uno.">
</picture>

### Revisar y fusionar pull requests

Lees el pull request junto a la conversación, abres sus archivos y lo fusionas sin salir de kuaky. Cada sesión puede trabajar en su propia copia del proyecto (un worktree de git), para que no se estorben. Los pull requests usan la [CLI de GitHub](https://cli.github.com/).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/pr-oscuro.webp">
  <img src="./docs/capturas/pr-claro.webp" width="100%" alt="Un pull request listo para fusionar, con el diff de uno de sus archivos, al lado del chat que lo abrió.">
</picture>

### Comparar modelos con la misma tarea

Elige dos o más. Cada uno la resuelve en su propia copia, y tú fusionas la que más te guste. Desde la versión 0.2.8.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/compare-oscuro.webp">
  <img src="./docs/capturas/compare-claro.webp" width="100%" alt="La misma tarea resuelta por Opus 5.6, Sonnet 5.6 y Codex, en tres columnas con su respuesta, su tiempo y las líneas que cambió.">
</picture>

### Y además

- **Agentes que se ayudan.** Uno puede abrir una sesión en otro y pasarle parte del trabajo.
- **Un editor cuando lo necesitas.** Archivos, búsqueda en el proyecto, terminales y servidores de lenguaje para ver errores, autocompletar e ir a la definición.
- **Diagramas y vista previa.** Un agente puede dibujarte un diagrama para explicar algo, o mostrarte tu app corriendo en una pestaña.

## Instalar

| Tu computadora | Descarga de la [última versión](https://github.com/Antony-potato/kuaky/releases/latest) |
| --- | --- |
| Mac con Apple Silicon | `kuaky-X.Y.Z-macos-arm64.zip` |
| Windows de 64 bits | `kuaky-X.Y.Z-windows-x64-setup.exe` |

> [!NOTE]
> Los instaladores todavía no están firmados, así que tu sistema te va a preguntar.
> - **Mac:** mueve `kuaky.app` a Aplicaciones y corre una vez `xattr -dr com.apple.quarantine /Applications/kuaky.app`.
> - **Windows:** si ves "Windows protegió tu PC", da clic en **Más información → Ejecutar de todas formas**. No necesitas ser administrador.

Para empezar:

1. **Elige un agente.** kuaky encuentra los que ya tienes con sesión iniciada. Si te falta alguno, instálalo en **Settings → Agents**.
2. **Abre una carpeta** con tu proyecto.
3. **Escribe el primer mensaje.**

Cuando sale una versión nueva, aparece el botón **Update** en la barra de título.

### Compilar desde el código

```bash
cargo run                  # abre kuaky
cargo test --workspace     # corre las pruebas
script/bundle-macos.sh     # macOS: crea target/release/bundle/kuaky.app
```

## Contribuir

Los arreglos chicos y enfocados son los que más fácil entran. Para un cambio grande, abre primero un issue para ponernos de acuerdo.

- Lee [CONTRIBUTING.md](./CONTRIBUTING.md) antes de abrir un pull request. El [CLA](./CLA.md) se firma una sola vez, en tu primer PR.
- ¿Encontraste un problema de seguridad? No abras un issue: ve [SECURITY.md](./SECURITY.md).
- Las [notas de diseño](./docs/) explican el stack y el plan.
- Las capturas se vuelven a tomar con `script/capturas/capturar.sh`.

## Licencia

kuaky es software libre: puedes usarlo, modificarlo y compartirlo bajo la [GNU General Public License v3.0 o posterior](./LICENSE). El código tomado de otros proyectos está en [THIRD_PARTY.md](./THIRD_PARTY.md).

## Marca y forks

La GPL aplica **solo al código**. No da ningún derecho sobre el nombre **kuaky**, su logo ni su ícono.

Si haces un fork o redistribuyes kuaky:

- **Usa tu propio nombre e ícono** en cualquier fork público, build, sitio web o tienda de apps.
- **Deja claro que tu proyecto no es oficial** y que no está afiliado ni respaldado por kuaky.

© 2026 Antonio Cortazar Jimenez
