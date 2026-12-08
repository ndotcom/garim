# SPDX-License-Identifier: GPL-3.0-or-later
#
# A listener on the loopback that stands in for Microsoft's address in the
# installer's device tests (installer.tests.ps1 dot-sources it): the test
# build's RuntimeUrl value points Setup's download at it, and the test asks
# afterwards whether anything connected. It accepts no connection and
# answers nothing: a connection is queued by Windows as soon as it is made,
# so asking afterwards whether one is waiting tells whether Setup tried
# to download. Only 127.0.0.1, on a port Windows picks.

# Starts a listener; returns its object and the address to give Setup.
function Start-LoopbackListener {
    $listener = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = ([Net.IPEndPoint]$listener.LocalEndpoint).Port
    return [pscustomobject]@{ Listener = $listener; Port = $port; Url = "http://127.0.0.1:$port/vc_redist.exe" }
}

# Whether a connection is waiting: something connected since the start, or
# since the last one Assert-ListenerDetects took. A listening socket is
# readable while a connection waits; $WaitMilliseconds is how long the
# check may wait for one (Socket.Poll waits on the socket, not a timer).
function Test-ListenerHit($Started, [int]$WaitMilliseconds = 0) {
    return $Started.Listener.Server.Poll($WaitMilliseconds * 1000, [Net.Sockets.SelectMode]::SelectRead)
}

# Proves that the listener sees a connection before a test relies on its
# seeing none: connects once, requires the hit, takes the connection and
# requires that none waits afterwards.
function Assert-ListenerDetects($Started) {
    if (Test-ListenerHit $Started) { throw 'the listener had a connection before the test made one' }
    $client = New-Object Net.Sockets.TcpClient
    try {
        $client.Connect([Net.IPAddress]::Loopback, $Started.Port)
        if (-not (Test-ListenerHit $Started 10000)) { throw 'the listener did not see a connection made to it' }
        $Started.Listener.AcceptTcpClient().Dispose()
    } finally { $client.Dispose() }
    if (Test-ListenerHit $Started) { throw 'the listener still had a connection after taking it' }
}

function Stop-LoopbackListener($Started) {
    $Started.Listener.Stop()
}
