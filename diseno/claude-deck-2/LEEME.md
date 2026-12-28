# Claude Deck 2: diseño para Rust + GPUI

Abre `abrir.html` en el navegador para ver todo. Funciona sin conexión.

| Carpeta | Contenido |
|---|---|
| `pantallas/` | Flujo, flujo de un agente, detalle de un archivo, global, detalle, chat amplio y centro de mando |
| `componentes/` | Agentes, herramientas, permisos, chat, pestañas, paneles, widgets y avisos |
| `tokens/` | Color, tipografía, espaciado, radios, y la nota de decisiones |
| `imagenes/` | Cada pantalla y tablero en PNG |
| `codigo/` | `tema.rs` para GPUI, `tokens.json`, y `visor.js`, que solo sirve para abrir estos HTML |
| `iconos/` | SVG de un solo color, para teñir con `text_color` |
| `fuentes/` | Geist y JetBrains Mono en TTF, con sus licencias |

Los archivos terminados en `-oscuro` son el mismo diseño en tema oscuro.

## Estructura de la ventana

- Barra de título propia de 40 px: pestañas de workspace, botón de tema, buscador, centro de mando y controles de ventana.
- Chat a la izquierda: 620 px por defecto, se arrastra entre 420 y 900. Nunca desaparece.
- Vista de agentes al centro: Flujo, Global o Detalle.
- Barra lateral derecha de 60 px: Salud, Ramas, Sprint y Terminal. Todo cerrado por defecto y uno abierto a la vez. Salud y sus vecinos abren un panel de 304 px; la terminal abre abajo, 176 px.
- Barra de estado de 26 px.

## Reglas de comportamiento

1. **Presente, no historial.** En la sesión, una llamada por agente. Al abrir un agente, las últimas 5 (opciones 3, 5 y 8).
2. Al pasar el límite, la llamada más vieja se borra de la memoria: `VecDeque` con tope fijo. Solo quedan los totales de llamadas, tokens y costo.
3. Lo que está en curso y lo que espera permiso no se borra.
4. **Nodo de archivo:** un clic muestra los cambios; «Ver detalle» abre el diff o el archivo completo en el lugar del flujo. El archivo completo se lee del disco al abrirlo y se suelta al cerrarlo. Si la llamada sale del límite, el archivo abierto sigue abierto.
5. **Permisos:** pegados al campo de texto, en orden de llegada, visibles en todas las vistas.
6. **Estado:** siempre símbolo, color y nombre. Nunca solo color. Una pestaña muestra el estado más urgente de sus agentes: permiso, error, ejecutando, pensando, terminado, en cola.
7. **Global:** cada agente vivo es una celda de 46 px con una frase que empieza por el verbo. Los terminados y en cola se encogen a una etiqueta.
8. **Acento terracota:** solo para lo que se puede pulsar o está elegido.
9. **Código y terminal:** oscuros en ambos temas.
10. **Movimiento:** con «reducir movimiento» de Windows, las animaciones quedan fijas.

## Usar `tema.rs`

```rust
cx.set_global(Tema::claro());
let t = cx.global::<Tema>();
div().bg(t.fondo_celda(estado)).border_1().border_color(t.borde_celda(estado))
```

Las rutas de `Estado::icono()` corresponden a `iconos/estados/`, así que `iconos/` puede ser la raíz de tu `AssetSource`.

`tema.rs` se revisó con el compilador de Rust usando tipos simulados de GPUI. Falta compilarlo con la versión de GPUI que uses.

## Datos de ejemplo

Los proyectos, agentes, costos y tiempos de las pantallas son inventados.
