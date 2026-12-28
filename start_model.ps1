# Starts the local model server. It listens on this computer only. Ctrl+C stops it.
param(
  [string]$Server = "$PSScriptRoot\runtime\llama-server.exe",
  [string]$Model = "$PSScriptRoot\models\Qwen3.5-0.8B-Q8_0.gguf",
  [int]$Port = 9931
)
foreach ($f in $Server, $Model) {
  if (-not (Test-Path $f)) { Write-Error "Missing: $f (see README.md)"; exit 1 }
}
& $Server -m $Model --host 127.0.0.1 --port $Port -ngl 99 -c 8192 -np 4
