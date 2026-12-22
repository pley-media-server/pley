# Tries the Microsoft Store's package on this computer (Windows, as administrator), as CI does:
#
#   apps/desktop/scripts/try-msix.ps1 -Out <folder>
#
# Signs a copy with a certificate made for it, installs it, opens it and waits for its window, then
# uninstalls it and removes the certificate. Leaves in <folder> a picture of the screen and, where
# the Windows App Certification Kit is installed, its report: the checks the Store runs first.
param(
    [string]$Package = "$PSScriptRoot/../src-tauri/target/release/bundle/msix/pley-desktop.msix",
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
[xml]$manifest = Get-Content -Raw "$PSScriptRoot/../msix/AppxManifest.xml"
$identity = $manifest.Package.Identity
$kits = "${env:ProgramFiles(x86)}\Windows Kits\10"
$signtool = Get-ChildItem "$kits\bin\*\x64\signtool.exe" | Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1

$work = Join-Path ([IO.Path]::GetTempPath()) "pley-msix-$PID"
New-Item -ItemType Directory $work | Out-Null
$signed = Join-Path $work 'pley-desktop.msix'
Copy-Item $Package $signed

$certificate = New-SelfSignedCertificate -Type Custom -Subject $identity.Publisher -KeyUsage DigitalSignature `
    -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(1) `
    -TextExtension '2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}'
try {
    $public = Join-Path $work 'pley.cer'
    Export-Certificate -Cert $certificate -FilePath $public | Out-Null
    Import-Certificate -FilePath $public -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
    & $signtool.FullName sign /fd SHA256 /sha1 $certificate.Thumbprint $signed
    if ($LASTEXITCODE -ne 0) { throw 'signtool could not sign the package' }

    # Add-AppxPackage is in Windows PowerShell's module.
    if ($PSEdition -eq 'Core') { Import-Module Appx -UseWindowsPowerShell -WarningAction SilentlyContinue }
    Add-AppxPackage -Path $signed
    $app = Get-AppxPackage -Name $identity.Name
    if (-not $app) { throw 'the package is not installed' }
    $id = "$($app.PackageFamilyName)!$($manifest.Package.Applications.Application.Id)"
    Write-Host "Installed $($app.PackageFullName), opened as $id"

    Start-Process "shell:AppsFolder\$id"
    $window = $null
    foreach ($second in 1..60) {
        Start-Sleep -Seconds 1
        $window = Get-Process pley-desktop -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -like "$($app.InstallLocation)\*" -and $_.MainWindowHandle -ne 0 } | Select-Object -First 1
        if ($window) { break }
    }
    if (-not $window) { throw 'no window opened within a minute' }
    # Time to draw its first page, or to fall over.
    Start-Sleep -Seconds 10
    $window.Refresh()
    if ($window.HasExited) { throw "the app closed by itself, with $($window.ExitCode)" }
    Write-Host "Its window: $($window.MainWindowTitle)"

    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $picture = [Drawing.Bitmap]::new($screen.Width, $screen.Height)
    [Drawing.Graphics]::FromImage($picture).CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
    $picture.Save((Join-Path $Out 'screen.png'), [Drawing.Imaging.ImageFormat]::Png)
    $window | Stop-Process -Force
    Remove-AppxPackage -Package $app.PackageFullName

    $appcert = "$kits\App Certification Kit\appcert.exe"
    if (Test-Path $appcert) {
        & $appcert reset | Out-Null
        & $appcert test -appxpackagepath $signed -reportoutputpath (Join-Path $Out 'certification.xml')
        Write-Host "The certification kit ended with $LASTEXITCODE"
    } else {
        Write-Host "The certification kit isn't installed here"
    }
} finally {
    Get-AppxPackage -Name $identity.Name -ErrorAction SilentlyContinue | ForEach-Object { Remove-AppxPackage -Package $_.PackageFullName }
    Get-ChildItem Cert:\LocalMachine\TrustedPeople, Cert:\CurrentUser\My | Where-Object Thumbprint -EQ $certificate.Thumbprint | Remove-Item
    Remove-Item -Recurse -Force $work
}
exit 0
