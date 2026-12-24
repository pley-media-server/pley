import Foundation
import PleyCommon
import PleyNetwork

/// Moving a sign-in to another of the server's addresses, when the saved
/// one stops answering (docs/API.md, "The server's other addresses").
/// Nothing but a proof's challenge goes to an address until the server
/// there has proved it holds the sign-in's key: an address that can't
/// prove it gets no token, and isn't used.
public enum AddressMove {
    /// How long each address gets to prove itself.
    public static let wait: Duration = .seconds(3)

    /// The first of `addresses`, tried one after another, where the server
    /// proves it holds `proof`'s key within `wait`; `nil` when none does.
    public static func firstProving(_ addresses: [String], proof: ServerProof, endpoints: EndpointClient,
                                    wait: Duration = AddressMove.wait,
                                    random: @escaping @Sendable (Int) -> Data = ServerProofs.randomBytes)
        async -> String? {
        for address in addresses {
            if Task.isCancelled { return nil }
            if await proves(address, proof: proof, endpoints: endpoints, wait: wait, random: random) {
                return address
            }
            Log.auth.info("another address of the server didn't prove itself")
        }
        return nil
    }

    /// Moves the sign-in kept for `old` to `new`, where the server just
    /// proved itself: the same tokens and key, with the issuer and the
    /// endpoints read from `new`'s metadata, checked as at sign-in (its
    /// issuer is `new` itself). Throws, and keeps the sign-in where it was,
    /// when they can't be read, or when a sign-in to another server is kept
    /// for `new`: that one is never overwritten.
    public static func moveSignIn(from old: String, to new: String, store: any TokenStore,
                                  endpoints: EndpointClient) async throws -> ServerMetadata {
        guard let kept = try await store.load(issuer: old) else { throw PleyError.signedOut }
        let metadata = try await ServerMetadata.fetch(new, endpoints: endpoints)
        if metadata.issuer != old, let there = try await store.load(issuer: metadata.issuer),
           there.proof == nil || there.proof?.serverId != kept.proof?.serverId {
            throw AuthError.otherServer
        }
        var moved = kept
        moved.issuer = metadata.issuer
        moved.tokenEndpoint = metadata.tokenEndpoint.absoluteString
        moved.revocationEndpoint = metadata.revocationEndpoint.absoluteString
        try await store.save(moved)
        try? await store.delete(issuer: old)
        return metadata
    }

    /// Whether the server at `address` proves it holds `proof`'s key within `wait`.
    static func proves(_ address: String, proof: ServerProof, endpoints: EndpointClient, wait: Duration,
                       random: @escaping @Sendable (Int) -> Data) async -> Bool {
        await withTaskGroup(of: Bool.self) { group in
            group.addTask {
                do {
                    try await ServerProofs.prove(proof, issuer: address, endpoints: endpoints, random: random)
                    return true
                } catch {
                    return false
                }
            }
            group.addTask {
                try? await Task.sleep(for: wait)
                return false
            }
            let first = await group.next() ?? false
            group.cancelAll()
            return first
        }
    }
}
