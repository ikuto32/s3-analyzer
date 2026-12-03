# Launcher for the release build. In this folder:  .\s3 live --http
# With this folder on PATH, just:  s3 live --http
$exe = Join-Path $PSScriptRoot 'rust\target\release\s3.exe'
if (-not (Test-Path $exe)) {
    Write-Error "s3.exe がありません。rust フォルダで cargo build --release を実行してください ($exe)"
    exit 1
}
& $exe @args
$code = $LASTEXITCODE
if ($code -eq -1073741515) {
    Write-Error "s3.exe の起動に必要な DLL が見つかりません (0xC0000135)。rust フォルダで cargo build --release を実行し直してください。"
}
exit $code
