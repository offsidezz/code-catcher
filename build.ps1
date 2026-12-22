# Собирает dist\CodeCatcher-Setup.exe (установщик) и dist\Ловец кодов.exe (тот же файл, работает без установки)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
# Иначе в файл попадут пути сборки с именем пользователя Windows. Переменная заменяет .cargo\config.toml, поэтому crt-static повторён.
$env:CARGO_ENCODED_RUSTFLAGS = '-Ctarget-feature=+crt-static', "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$PSScriptRoot=." -join [char]0x1f
cargo build --release
if ($LASTEXITCODE) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\codecatcher.exe 'dist\Ловец кодов.exe' -Force
Copy-Item target\release\codecatcher.exe 'dist\CodeCatcher-Setup.exe' -Force
Get-ChildItem dist\*.exe | Select-Object Name, Length
