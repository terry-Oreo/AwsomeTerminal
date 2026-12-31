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
    $duration = 0
    if ($entry -and $entry.Id -ne $global:OreoTermLastHistory) {
        $global:OreoTermLastHistory = $entry.Id
        # The first entry can be this initialization script.
        if ($global:OreoTermSequence -gt 0 -and $entry.CommandLine -notmatch '^\s' -and $entry.CommandLine.Length -lt 512) {
            $command = $entry.CommandLine
            $duration = [long]($entry.EndExecutionTime - $entry.StartExecutionTime).TotalMilliseconds
        }
    }
    function Hex([string] $value) {
        [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($value)).Replace('-', '')
    }
    $global:OreoTermSequence++
    $machine = Hex ($env:USERNAME + '@' + $env:COMPUTERNAME)
    $directory = Hex $PWD.Path
    # Windows PowerShell rejects titles longer than 1023 UTF-16 code units.
    $title = "OreoTerm/ps/$global:OreoTermSequence/$code/$machine/$directory/"
    $encoded = Hex $command
    if ($title.Length + $encoded.Length -le 1023) { $title += $encoded }
    if ($duration -ge 1000 -and ($title + "/$duration").Length -le 1023) { $title += "/$duration" }
    if ($title.Length -le 1023) { $Host.UI.RawUI.WindowTitle = $title }
    $text
}
