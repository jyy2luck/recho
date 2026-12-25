param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
$licenses = 'app/build/release/licenses'
New-Item -ItemType Directory -Force dist,"$licenses/fonts" | Out-Null
Copy-Item -LiteralPath LICENSE-MIT,LICENSE-APACHE,LICENSE-BRAND,NOTICE -Destination $licenses
Copy-Item -LiteralPath desktop/assets/fonts/NOTICE,desktop/assets/fonts/SOURCES.md,desktop/assets/fonts/Geist-OFL.txt -Destination "$licenses/fonts"
Compress-Archive -LiteralPath app/build/release/recho.exe,$licenses -DestinationPath "dist/recho-windows-$Version.zip" -Force
$compiler = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (!(Test-Path -LiteralPath $compiler)) { $compiler = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" }
& $compiler "/DVersion=$Version" scripts/recho.iss
if ($LASTEXITCODE -ne 0) { throw 'Installer build failed' }
