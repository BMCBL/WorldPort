param(
    [Parameter(Mandatory)][string]$BmcblRoot,
    [string]$Revision = 'HEAD'
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
# Export committed inputs only. Do not mirror build trees, raw research
# captures, or incidental changes in the developer's launcher checkout.
python -I (Join-Path $PSScriptRoot 'sync_vendor.py') $BmcblRoot $Revision
exit $LASTEXITCODE
