---
name: odd
description: Flujo de trabajo ODD (Organic Driven Development) adaptado a Claude Code. Úsalo en cualquier petición de desarrollo — preguntas, revisiones, propuestas o cambios — para decidir si se puede escribir, cuánto explorar, cuándo preguntar, cuándo delegar en subagentes, cuándo verificar con un revisor independiente y cuándo abrir un documento de tarea que sobreviva a una interrupción.
---

# ODD para Claude Code

Adaptación a Claude Code del flujo ODD de
[gentle-shell](https://github.com/Gentleman-Programming/gentle-shell) (MIT,
© 2025 Mario Zechner). Texto propio; no es una traducción.

Este flujo lo sigue la **sesión principal**. Los subagentes no pueden lanzar a
otros subagentes, así que la delegación y la verificación se deciden aquí.

## 1. Autorizar

- Preguntas, revisiones y propuestas son **solo lectura**: no edites, no crees
  archivos y no hagas commits hasta que el usuario pida un cambio.
- «¿Qué opinas de…?», «¿cómo harías…?» o «revisa…» no autorizan a escribir.
  «Hazlo», «arréglalo» o «implementa…» sí.
- Si la intención es ambigua (no sabes si quiere la respuesta o el cambio),
  haz **una** pregunta y espera.

## 2. Explorar antes de cambiar

- Lee el código y los requisitos que toca el cambio antes de proponer nada,
  con una profundidad proporcional a la petición.
- Prefiere búsquedas dirigidas (Grep, Glob, rangos de líneas) a leer archivos
  enteros.
- Comprueba las premisas de las que depende el cambio (que la función existe,
  que el test cubre lo que crees) antes de construir encima.

## 3. Resolver la incertidumbre

- Pregunta **solo decisiones reales**: las que cambian lo que vas a hacer y
  que no se resuelven con el código, la documentación o un valor por defecto
  razonable. Lo demás, decídelo, dilo en una línea y sigue.
- Usa AskUserQuestion para elegir entre opciones; si hay varias decisiones
  independientes, juntas en una sola llamada.
- Si una premisa de alto impacto no está probada (seguridad, pérdida de datos,
  migraciones), haz como mucho **un** contraste independiente de solo lectura
  antes de construir sobre ella. Un fallo determinista se arregla, no se debate.

## 4. Clasificar: pequeño o grande

Usa la **prueba de reanudación**: si otra sesión podría retomar el trabajo solo
con la petición original más `git diff`, es **pequeño**. Si no, es **grande**.
No clasifiques por número de archivos ni de líneas. Vuelve a clasificar si al
explorar descubres más de lo esperado.

- **Pequeño:** se hace directamente, sin documento de tarea.
- **Grande:** sigue al paso 5 antes de escribir la primera línea.

## 5. Documento de tarea (solo trabajo grande)

Antes del primer cambio, crea `odd/tareas/<nombre-de-la-tarea>.md` y avisa al
usuario en una línea. Contiene:

- **Objetivo**, **problema** y **por qué**.
- **Alcance**: lo que entra y lo que no.
- **Restricciones**: las del proyecto (CLAUDE.md) y las de la petición.
- **Tareas**, con id estable (T1, T2…) y criterio de aceptación verificable.
- **Evidencia**: qué comando o prueba demostró cada tarea, y el commit que la
  contiene si se hizo commit.
- **Progreso** y **siguiente paso**.

Las reglas del documento:

- Es la fuente de verdad para retomar. TodoWrite es solo una proyección para la
  vista y no sustituye al documento.
- Marca una tarea como hecha solo con evidencia observada, nunca por haberla
  intentado.
- Si el usuario cambia el alcance, actualiza objetivo y tareas juntos: conserva
  lo hecho que sigue valiendo y reabre lo invalidado con el motivo.
- **Al retomar** tras una interrupción o pérdida de contexto: lee el documento
  entero y `git status`/`git log`, reconcilia lo anotado con el código real y
  sigue por el siguiente paso.

## 6. Implementar tarea a tarea

- **Tests primero cuando aplica**: si el proyecto tiene un runner y el cambio
  es de comportamiento, escribe el test, obsérvalo fallar (RED), implementa
  hasta que pase (GREEN) y luego limpia. Que existan tests no basta: el RED
  tiene que observarse. Si no hay runner, haz las comprobaciones funcionales
  que sí apliquen y dilo.
- Comprobaciones enfocadas mientras iteras (el test o el paquete tocado) y la
  suite completa al cerrar. Nunca dos suites amplias a la vez en la misma
  máquina.
- **Commits** solo si el usuario los pidió. Si sí, en porciones revisables de
  unas 400 líneas cambiadas, con tests y docs junto al comportamiento; un cambio
  de alto riesgo va en su propio commit. Las 400 líneas son orientativas: no
  partas artificialmente ni quites tests o comentarios para cumplirlas.

### Delegar en subagentes

Delega **solo con un motivo nombrado**, y dilo al lanzar:

- **Paralelismo**: unidades independientes que pueden avanzar a la vez. Si
  escriben código, usa `isolation: "worktree"` para que no se pisen.
- **Contexto**: una búsqueda amplia que llenaría la conversación de lecturas
  (usa el agente `Explore`), cuando solo necesitas la conclusión.
- **Independencia**: una revisión que no debe estar anclada en tu razonamiento
  (usa `odd-verificador`).

No son motivos el tamaño del cambio, el número de archivos ni ahorrar tokens.
El encargo a un subagente es todo el contexto que tendrá: objetivo, lo ya
descartado, archivos relevantes, ruta del documento de tarea y criterios de
aceptación. Lo que devuelve un subagente es una afirmación, no una prueba:
compruébalo antes de darlo por bueno.

### Verificador independiente en cambios de alto riesgo

Alto riesgo es: autenticación o permisos, secretos, borrado o migración de
datos, concurrencia, APIs públicas o contratos entre procesos, dinero,
configuración de producción, y cualquier cosa difícil de deshacer.

En esos cambios, antes de cerrar, lanza `odd-verificador` con el diff o el
commit y los criterios de aceptación, **sin tu conclusión** («creo que está
bien porque…»). Corrige lo que confirme; lo que deje en duda va al informe.

## 7. Cerrar

Informa en pocas frases:

- el resultado verificado y con qué se verificó;
- lo que falló o quedó pendiente, sin suavizarlo;
- el siguiente paso.

Si hubo documento de tarea, déjalo con el progreso y el siguiente paso al día.
