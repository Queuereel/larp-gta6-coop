@echo off
:: HOST ONLY — Run as Administrator once if Windows Firewall blocks your friend's UDP packets.
netsh advfirewall firewall show rule name="larp-coop UDP 27960" >nul 2>&1
if %errorlevel%==0 (
    echo Firewall rule "larp-coop UDP 27960" already exists.
) else (
    netsh advfirewall firewall add rule name="larp-coop UDP 27960" dir=in action=allow protocol=UDP localport=27960
    echo Added inbound UDP 27960 firewall rule for larp co-op host.
)
pause
