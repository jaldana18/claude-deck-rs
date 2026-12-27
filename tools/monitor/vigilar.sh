#!/usr/bin/env bash
# Vigila el avance de Claude Deck RS y emite una línea por evento (para Monitor).
# Solo emite cuando algo cambia, para no inundar la conversación.
RAIZ=/c/Users/jaldana/Documents/herramientas
BACK=$RAIZ/claude-deck-rs
FRONT=$RAIZ/claude-deck-rs-frontend
REGISTRO=$BACK/docs/seguimiento.md
INACTIVIDAD_MIN=20

prev_back=$(git -C "$BACK" log -1 --format=%h backend 2>/dev/null)
prev_front=$(git -C "$BACK" log -1 --format=%h frontend 2>/dev/null)
prev_cargo=""
prev_inactivo=""
prev_sin_motivo=""

while true; do
  for rama in backend frontend; do
    h=$(git -C "$BACK" log -1 --format=%h "$rama" 2>/dev/null)
    var="prev_${rama:0:4}"
    [ "$rama" = backend ] && prev=$prev_back || prev=$prev_front
    if [ -n "$h" ] && [ "$h" != "$prev" ]; then
      echo "COMMIT $rama: $(git -C "$BACK" log -1 --format='%h %s' "$rama")"
      [ "$rama" = backend ] && prev_back=$h || prev_front=$h
    fi
  done

  n=$(tasklist //FO CSV //NH 2>/dev/null | grep -ciE '^"(cargo|rustc)\.exe"' || true)
  [ "$n" -gt 0 ] && cargo=ocupado || cargo=libre
  if [ "$cargo" != "$prev_cargo" ]; then
    echo "CARGO $cargo ($n procesos cargo/rustc)"
    prev_cargo=$cargo
  fi

  reciente=$(find "$FRONT" \( -path "$FRONT/target" -o -path "$FRONT/.git" \) -prune -o \
    -type f -mmin -"$INACTIVIDAD_MIN" -print -quit 2>/dev/null)
  if [ -z "$reciente" ] && [ "$cargo" = libre ]; then inactivo=si; else inactivo=no; fi
  if [ "$inactivo" != "$prev_inactivo" ]; then
    [ "$inactivo" = si ] && echo "ALERTA frontend: ${INACTIVIDAD_MIN} min sin cambios de archivos ni compilación"
    [ "$inactivo" = no ] && [ -n "$prev_inactivo" ] && echo "frontend: vuelve a haber actividad"
    prev_inactivo=$inactivo
  fi

  sin_motivo=$(grep -E '\| Encolado \|' "$REGISTRO" 2>/dev/null | grep -v 'Motivo:' | cut -d'|' -f2 | sed 's/^ *//;s/ *$//' | paste -sd ';' -)
  if [ "$sin_motivo" != "$prev_sin_motivo" ]; then
    [ -n "$sin_motivo" ] && echo "ALERTA registro: encolado sin motivo: $sin_motivo"
    prev_sin_motivo=$sin_motivo
  fi

  sleep 60
done
