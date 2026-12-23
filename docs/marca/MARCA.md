# Marca kuaky

Logo oficial elegido el 23 de diciembre de 2026: "Pato de terminal".
Resumen visual: [guia.png](guia.png)

## Idea

Es el `>_` de la terminal, hecho pato.

- **Cabeza:** un círculo con el ojo hacia adelante. Mide lo mismo que las letras del nombre.
- **Pico:** el `>` que espera tu comando. Volteado, es el brazo de las dos "k".
- **Raya roja:** el cursor, y también la bufanda del pato. La "y" baja hasta la misma línea.
- **Frase de marca (propuesta):** Tus agentes trabajan. Si te necesitan, kuack.
- **En inglés:** Your agents work. If they need you, quack.

## Logo

| Archivo en `logo/` | Cuándo usarlo |
|---|---|
| `kuaky-horizontal.svg` | Versión principal: web, README, documentos |
| `kuaky-apilado.svg` | Espacios casi cuadrados: portadas, stickers |
| `kuaky-simbolo.svg` | Donde ya se sabe que es kuaky: avatar, esquina de una pantalla |
| `kuaky-nombre.svg` | Cuando el símbolo ya aparece cerca |

Cada una tiene cuatro acabados:

| Terminación | Fondo |
|---|---|
| (sin terminación) | Claros: Papel, Pluma o blanco |
| `-fondo-oscuro` | Sumi u otro fondo casi negro |
| `-una-tinta-negro` | Pico, grabados, sellos, impresión a una tinta |
| `-una-tinta-blanco` | Bermellón, Añil, fotos oscuras |

`logo/png/` tiene las versiones a color sin fondo. Usa el SVG siempre que se pueda.

**Espacio libre:** deja alrededor, como mínimo, dos veces el alto de la raya roja.

**Tamaño mínimo**

| Versión | Pantalla | Impreso |
|---|---|---|
| Horizontal | 80 px de ancho | 20 mm |
| Apilada | 56 px | 15 mm |
| Símbolo | 32 px | 8 mm |
| Símbolo chico (`favicon/kuaky-simbolo-chico*.svg`) | 16 px | No usar |

Las medidas de impresión son un punto de partida: no se ha hecho ninguna prueba en papel.

**No**

- No cambies los colores ni le quites la raya roja.
- No lo voltees: el pico siempre apunta a la derecha, como el `>`.
- No lo metas en un círculo rojo o naranja: se parecería a DuckDuckGo.
- No lo estires ni lo inclines, y no le pongas sombras, contornos o degradados.
- No escribas el nombre con otra letra: usa los archivos.
- No uses un ícono alterno ni el pato de cuadros en lugar del logo.

## Íconos de la app

| Archivo en `iconos/` | Para qué |
|---|---|
| `kuaky-oficial.svg` · `.icns` · `.ico` · `png/` | El ícono oficial |
| `kuaky-oficial-chico.svg` | El mismo, redibujado para 16, 32 y 48 px. El `.icns` y el `.ico` ya lo incluyen |
| `alternos/` | Tres líneas, Patos en fila, De frente, Cartel y Tres formas |

Los alternos son solo para que cada quien personalice el ícono de su app, en **Settings → Appearance → App icon** (macOS). No van en la web, el instalador ni las redes.

El alterno se ve en el Dock mientras kuaky está abierta; al cerrarla vuelve el oficial. Escribirlo dentro de `kuaky.app` rompería su firma.

**Copias que usa la app.** Si cambias un dibujo, actualiza también:

- `assets/icon/`: el oficial (`kuaky.svg`, `kuaky.icns` y `kuaky.ico`). Copia el `.icns` al final: si el SVG es más nuevo, `script/bundle-macos.sh` lo vuelve a generar y se pierde el dibujo chico.
- `crates/kuaky/assets/app-icons/`: los seis en PNG de 512 px, para Settings y el Dock.

`favicon/` tiene los íconos para una página web: `favicon.svg`, `favicon.ico`, `apple-touch-icon.png` y los de 192 y 512 px. `icono-512-recortable.png` es para Android, que recorta el ícono en círculo.

## El pato

El logo firma; el pato acompaña. Es el mismo de la app (`crates/kuaky/src/mascot.rs`), exportado en nueve poses.

| Pose en `pato/` | Úsala para |
|---|---|
| `de-pie` | Presentarlo, pantallas vacías |
| `escribe` · `lee` · `corre` · `piensa` | Un agente trabajando |
| `en-equipo` | Varios agentes a la vez |
| `te-necesita` | Permisos y preguntas |
| `termino` | Algo quedó listo |
| `duerme` | No hay nada corriendo |

- Sobre fondos claros usa los archivos `-fondo-claro`: llevan contorno para que no se pierda.
- Siempre en cuadros, de perfil hacia la derecha y con su bufanda. Agrándalo en múltiplos enteros para que los cuadros no se borren.
- Uno por pantalla. En errores graves o temas de dinero, mejor sin pato.

## Colores

Son los que ya usan los temas Sumi y Papel de la app.

| Nombre | Hex | RGB | Uso |
|---|---|---|---|
| Sumi | `#14120F` | 20, 18, 15 | Fondo oscuro |
| Pluma | `#EFE8D8` | 239, 232, 216 | Logo y texto sobre Sumi |
| Pico | `#D99A3C` | 217, 154, 60 | Pico sobre oscuro, detalles |
| Bermellón | `#D1402A` | 209, 64, 42 | Raya sobre oscuro, acción, aviso |
| Papel | `#F3ECDD` | 243, 236, 221 | Fondo claro |
| Tinta | `#1B1915` | 27, 25, 21 | Logo y texto sobre Papel |
| Ocre | `#B7791F` | 183, 121, 31 | Pico sobre claro |
| Bermellón hondo | `#C8371F` | 200, 55, 31 | Raya sobre claro |
| Ceniza | `#A89D8A` | 168, 157, 138 | Texto secundario sobre Sumi |
| Tierra | `#5E574B` | 94, 87, 75 | Texto secundario sobre Papel |
| Añil | `#243C74` | 36, 60, 116 | Gráficos sobre claro |
| Añil claro | `#7D97C9` | 125, 151, 201 | Gráficos sobre oscuro |

El rojo es para lo que pide atención. Si hay mucho, deja de avisar. Nada de tonos neón.

**Contraste medido** (texto normal necesita 4.5; texto grande y gráficos, 3):

| Combinación | Contraste | ¿Texto normal? |
|---|---|---|
| Pluma sobre Sumi | 15.3 | Sí |
| Tinta sobre Papel | 14.9 | Sí |
| Añil sobre Papel | 9.1 | Sí |
| Pico sobre Sumi | 7.7 | Sí |
| Ceniza sobre Sumi | 7.0 | Sí |
| Añil claro sobre Sumi | 6.4 | Sí |
| Tierra sobre Papel | 6.1 | Sí |
| `#FFFAF2` sobre Bermellón (botón) | 4.5 | Sí, justo |
| Bermellón hondo sobre Papel | 4.4 | No, solo texto grande y gráficos |
| Bermellón sobre Sumi | 4.0 | No, solo texto grande y gráficos |
| Ocre sobre Papel | 3.1 | No, solo gráficos |

Para imprimir, pide una prueba de color: no hay valores CMYK ni Pantone definidos.

## Tipografías

| Uso | Tipografía | Peso |
|---|---|---|
| Títulos y frases | [Shippori Mincho](https://fonts.google.com/specimen/Shippori+Mincho) | 400 |
| Texto y botones | [Geist](https://fonts.google.com/specimen/Geist) | 400 y 600 |
| Código, etiquetas, cifras y tablas | [Geist Mono](https://fonts.google.com/specimen/Geist+Mono) | 400 y 500 |

Las tres tienen licencia SIL Open Font License, que permite uso comercial e incluirlas en la app, y cubren español e inglés. Las cifras de Shippori Mincho no tienen el mismo ancho: en tablas usa Geist Mono.

La app usa hoy Hiragino Mincho en los títulos. Viene con macOS, pero no se puede distribuir; por eso fuera de la app va Shippori Mincho.

## Tono de voz

Como alguien del equipo que avisa y se quita: directo, tranquilo y con poquito humor. De tú, frases cortas. El nombre va siempre en minúsculas: kuaky.

| Momento | Sí | En la app (inglés) | No |
|---|---|---|---|
| Pide permiso | Codex quiere borrar 3 archivos. ¿Lo dejas? | Codex wants to delete 3 files. Allow it? | Se requiere autorización para proceder |
| Terminó | Listo. Cambió 4 archivos. | Done. 4 files changed. | ¡¡Tarea completada con éxito!! 🎉 |
| Falló | No pude abrir la rama: ya existe. | Couldn't create the branch: it already exists. | Ups, algo salió mal |
| Qué es kuaky | Todos tus agentes de código en una ventana. | All your coding agents in one window. | Revoluciona tu flujo de desarrollo con IA |

El "kuack" se usa poco: en la frase de marca o una novedad, nunca en un error.

## Pendiente

- No se ha buscado si el nombre o el logo se parecen a una marca registrada. Antes de registrarla, consulta a un especialista.
- El README ya aclara que la GPL no cubre el nombre, el logo ni el ícono. Del pato no dice nada, y su dibujo vive en el código (`mascot.rs`): decide si también quieres reservarlo.

En `bocetos/` están todas las propuestas anteriores.
