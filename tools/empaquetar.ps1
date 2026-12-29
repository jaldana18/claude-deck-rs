# Genera target\dist\ClaudeDeck-Setup-X.Y.Z.exe, con la version de deck-app.
# Ese nombre exacto es el que buscan los actualizadores de la v1 y de esta app
# en la Release, cuyo tag debe ser vX.Y.Z.
$ErrorActionPreference = 'Stop'
$raiz = Split-Path $PSScriptRoot
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
$linea = Select-String -Path "$raiz\crates\deck-app\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1
$version = $linea.Matches[0].Groups[1].Value

# Sin depender del Visual C++ Redistributable, que puede no estar instalado.
$antes = $env:RUSTFLAGS
$env:RUSTFLAGS = '-C target-feature=+crt-static'
Push-Location $raiz
try {
    & $cargo build --release -p deck-app
    if ($LASTEXITCODE) { throw 'no compila deck-app' }
    & $cargo build --release -p instalador
    if ($LASTEXITCODE) { throw 'no compila el instalador' }
} finally {
    Pop-Location
    $env:RUSTFLAGS = $antes
}

$app = Get-Item "$raiz\target\release\deck-app.exe"
$setup = Get-Item "$raiz\target\release\instalador.exe"
if ($setup.Length -le $app.Length) { throw 'el instalador no lleva la app dentro' }
$dist = New-Item -ItemType Directory -Force "$raiz\target\dist"
$salida = Join-Path $dist "ClaudeDeck-Setup-$version.exe"
Copy-Item $setup $salida -Force
# Para leer los informes de fallo de esta version; no se distribuye.
Copy-Item "$raiz\target\release\deck_app.pdb" (Join-Path $dist "deck_app-$version.pdb") -Force
Get-FileHash $salida -Algorithm SHA256 | Format-List Path, Hash
