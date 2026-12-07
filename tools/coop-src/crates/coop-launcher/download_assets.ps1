$urls = @(
    "https://raw.githubusercontent.com/RockstarGames/GTA-VI/main/assets/logo.png",
    "https://raw.githubusercontent.com/rockstargames/gta-vi/main/logo.png",
    "https://raw.githubusercontent.com/rockstargames/gta-vi/master/logo.png"
)
$outdir = "C:\Users\Administrator\Desktop\larp\tools\coop-src\crates\coop-launcher\assets"
foreach ($url in $urls) {
    try {
        $filename = $url.Split('/')[-1]
        $outpath = Join-Path $outdir $filename
        Invoke-WebRequest -Uri $url -OutFile $outpath -TimeoutSec 15
        Write-Host "Downloaded: $filename"
    } catch {
        Write-Host "Failed: $url - $($_.Exception.Message)"
    }
}
