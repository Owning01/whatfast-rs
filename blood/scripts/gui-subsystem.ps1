param([Parameter(Mandatory=$true)][string]$Exe)
# Flips the PE optional-header Subsystem field from CONSOLE (3) to GUI (2) so
# launching Whatfast Blood does not open a console window.
$b = [System.IO.File]::ReadAllBytes($Exe)
$pe = [System.BitConverter]::ToInt32($b, 0x3C)
$opt = $pe + 24
if ([System.BitConverter]::ToUInt16($b, $opt) -ne 0x20b) { Write-Error "not a PE32+ image"; exit 1 }
$cur = [System.BitConverter]::ToUInt16($b, $opt + 68)
if ($cur -eq 2) { Write-Output "subsystem already GUI"; exit 0 }
$b[$opt + 68] = 2
$b[$opt + 69] = 0
[System.IO.File]::WriteAllBytes($Exe, $b)
Write-Output ("subsystem: {0} -> 2 (GUI)" -f $cur)
