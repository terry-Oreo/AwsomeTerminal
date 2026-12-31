# ConPTY can combine adjacent title changes. Send all three markers together.
$global:OreoTermPreviousPrompt = $function:prompt
$global:OreoTermLastHistory = 0
$global:OreoTermSequence = 0
function global:prompt {
    $ok = $?
    $code = if ($ok) { 0 } elseif ($LASTEXITCODE) { $LASTEXITCODE } else { 1 }
    $text = & $global:OreoTermPreviousPrompt
    $entry = Get-History -Count 1
    $command = ''
    if ($entry -and $entry.Id -ne $global:OreoTermLastHistory) {
        $global:OreoTermLastHistory = $entry.Id
        if ($entry.CommandLine -notmatch '^\s' -and $entry.CommandLine.Length -le 2048) {
            $command = $entry.CommandLine
        }
    }
    function Hex([string] $value) {
        [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($value)).Replace('-', '')
    }
    $global:OreoTermSequence++
    $machine = Hex ($env:USERNAME + '@' + $env:COMPUTERNAME)
    $directory = Hex $PWD.Path
    $Host.UI.RawUI.WindowTitle = "OreoTerm/ps/$global:OreoTermSequence/$code/$machine/$directory/$(Hex $command)"
    $text
}
