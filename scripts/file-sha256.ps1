# Works in Windows PowerShell 5.1 and PowerShell 7 without module auto-loading.
function Get-PortableFileSha256 {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)

    $algorithm = [System.Security.Cryptography.SHA256]::Create()
    try {
        $inputFile = [System.IO.File]::OpenRead($LiteralPath)
        try {
            return [System.BitConverter]::ToString($algorithm.ComputeHash($inputFile)).Replace('-', '').ToLowerInvariant()
        } finally {
            $inputFile.Dispose()
        }
    } finally {
        $algorithm.Dispose()
    }
}
