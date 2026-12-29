param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)
New-Item -ItemType Directory -Force dist | Out-Null
Compress-Archive -LiteralPath app/build/release/recho.exe -DestinationPath "dist/recho-windows-$Version.zip" -Force
$compiler = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
if (!(Test-Path -LiteralPath $compiler)) { $compiler = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" }
& $compiler "/DVersion=$Version" scripts/recho.iss
if ($LASTEXITCODE -ne 0) { throw 'Installer build failed' }
