// SPDX-License-Identifier: GPL-3.0-or-later

// The rules of the extension's sink consume loop, kept pure so they can be
// tested: how long to wait between consume calls, which feeder owns the
// loop, and whether the Mac slept between two calls.

/// The wait before the next consume call. A frame is expected about once a
/// frame interval, so after one the loop rests for two thirds of an
/// interval; when the framework says more are queued it calls again at
/// once. After an empty call the wait starts short and doubles up to a cap,
/// so a feeder that went quiet costs little and a call that returns at once
/// cannot spin; any frame starts the idle wait over. (The idea of backing
/// off like this comes from heathdutton/FastBG, which has no licence: no
/// code of it is used.)
public struct SinkPacing {
    public static let firstIdleWait = 0.004
    public static let longestIdleWait = 0.1

    /// Seconds to rest after a frame when no more are queued.
    public let restAfterFrame: Double

    /// `frameDuration` in seconds.
    public init(frameDuration: Double) {
        restAfterFrame = frameDuration * 2 / 3
    }

    /// `idleWait` is the value the previous call returned (start with
    /// `firstIdleWait`). Returns the seconds to wait now, and the idle wait
    /// to pass in next time.
    public func next(deliveredFrame: Bool, moreWaiting: Bool, idleWait: Double) -> (
        wait: Double, idleWait: Double
    ) {
        guard !deliveredFrame else {
            return (moreWaiting ? 0 : restAfterFrame, Self.firstIdleWait)
        }
        return (idleWait, Swift.min(idleWait * 2, Self.longestIdleWait))
    }
}

/// Which feeder the one consume loop serves. Every start of a loop gets a
/// new generation; a loop step whose generation is not the current one
/// stops. The newest authorised client is the one a start uses, and a newer
/// client authorised while a loop runs takes the loop over (the framework
/// may not start the sink again for it). A stop ends the loop; a disconnect
/// ends it only when the owner leaves. (The idea of numbering sink sessions
/// is in FastBG and in andrew-craig/lensbar, neither of which has a
/// licence: no code of either is used.)
public struct SinkSession<Client: Equatable> {
    /// The client the running loop consumes from; nil when none runs.
    public private(set) var owner: Client?
    private var newest: Client?
    private var generation = 0

    public init() {}

    /// A client was authorised. Returns the loop to start when it takes a
    /// running loop over from another client.
    public mutating func authorised(_ client: Client) -> (client: Client, generation: Int)? {
        newest = client
        guard let owner, owner != client else { return nil }
        return begin(client)
    }

    /// The sink was started: a new loop for the newest authorised client,
    /// or nil when there is none.
    public mutating func started() -> (client: Client, generation: Int)? {
        newest.map { begin($0) }
    }

    public mutating func stopped() {
        endLoop()
    }

    public mutating func disconnected(_ client: Client) {
        if newest == client { newest = nil }
        if owner == client { endLoop() }
    }

    /// Whether the loop of `generation` may make another call.
    public func continues(_ generation: Int) -> Bool {
        owner != nil && generation == self.generation
    }

    private mutating func begin(_ client: Client) -> (client: Client, generation: Int) {
        generation &+= 1
        owner = client
        return (client, generation)
    }

    private mutating func endLoop() {
        generation &+= 1
        owner = nil
    }
}

/// Sleep shows as the gap between `CLOCK_MONOTONIC_RAW`, which counts while
/// the Mac sleeps, and `CLOCK_UPTIME_RAW`, which does not.
public enum SleepCheck {
    /// The gap in nanoseconds; zero when the readings came in an order that
    /// would make it negative.
    public static func offset(monotonic: UInt64, uptime: UInt64) -> UInt64 {
        monotonic >= uptime ? monotonic - uptime : 0
    }

    /// True when the gap grew by more than `frameInterval` from `from` to
    /// `to`: the Mac slept in between. Smaller changes are the two clocks
    /// being read a moment apart.
    public static func slept(from: UInt64, to: UInt64, frameInterval: UInt64) -> Bool {
        to > from && to - from > frameInterval
    }
}
