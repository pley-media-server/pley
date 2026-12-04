import PleyModel
import PleyScreens
import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// Manage server → Invitations: the links that make an account, newest
/// first, with their state, copied, shared and deleted; New invitation
/// makes one.
struct InvitationsView: View {
    @ObservedObject private var app: AppModel
    @StateObject private var model: InvitationsModel
    @State private var deleting: Invitation?

    init(app: AppModel) {
        self.app = app
        _model = StateObject(wrappedValue: InvitationsModel(app: app))
    }

    var body: some View {
        AdminGate(app: app, lost: model.lost) {
            AdminLoaded(load: model.invitations, retry: model.open) { invitations in
                if invitations.isEmpty {
                    StateView(kind: .empty(symbol: "envelope", text: InvitationsWords.emptyDescription,
                                           action: (InvitationsWords.new, { app.shell.open(.newInvitation) })))
                } else {
                    List {
                        Section {
                            ForEach(invitations.sorted { $0.createdAt > $1.createdAt }) { invitation in
                                row(invitation)
                            }
                        } header: {
                            Text(InvitationsWords.description)
                        }
                    }
                    .refreshable { await model.open() }
                }
            }
        }
        .navigationTitle(AdminSection.invitations.title)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button(InvitationsWords.new, systemImage: "plus") { app.shell.open(.newInvitation) }
                    .accessibilityIdentifier("invitations.new")
            }
        }
        .task { await model.open() }
        .confirmationDialog(InvitationsWords.deleteTitle,
                            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            titleVisibility: .visible, presenting: deleting) { invitation in
            Button(AdminWords.delete, role: .destructive) { Task { await model.delete(invitation) } }
        } message: { _ in
            Text(InvitationsWords.deleteMessage)
        }
    }

    private func row(_ invitation: Invitation) -> some View {
        let state = InvitationState(invitation, now: model.now)
        let access = AccessChoice(invitation)
        return VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(invitation.note.flatMap { $0.isEmpty ? nil : $0 } ?? invitation.code)
                    .font(.body.weight(.medium)).lineLimit(1)
                Spacer()
                AdminBadge(text: state.label, tint: state == .active ? .accentColor : .secondary)
            }
            Text([AccessWords.libraries(access, model.libraries), AccessWords.limit(access, model.ratingSystems)]
                .compactMap { $0 }.joined(separator: " · "))
                .font(.footnote).foregroundStyle(.secondary)
            Text(details(invitation, state)).font(.caption).foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
        .swipeActions {
            Button(AdminWords.delete, systemImage: "trash", role: .destructive) { deleting = invitation }
        }
        .contextMenu {
            if let link = model.link(invitation) {
                Button(InvitationsWords.copyLink, systemImage: "doc.on.doc") { copy(link) }
                ShareLink(item: link) { Label(InvitationsWords.share, systemImage: "square.and.arrow.up") }
            }
            Button(AdminWords.delete, systemImage: "trash", role: .destructive) { deleting = invitation }
        }
        .accessibilityAction(named: InvitationsWords.copyLink) { if let link = model.link(invitation) { copy(link) } }
        .accessibilityAction(named: AdminWords.delete) { deleting = invitation }
        .accessibilityIdentifier("invitations.row.\(invitation.code)")
    }

    /// "3 sign-ups left · expires in 5 days · created 2 days ago".
    private func details(_ invitation: Invitation, _ state: InvitationState) -> String {
        var parts: [String] = []
        if state == .active { parts.append(InvitationsWords.signUpsLeft(invitation.usesLeft)) }
        if let expires = invitation.expiresAt {
            let when = Words.relative(expires, now: model.now)
            parts.append(state == .expired ? InvitationsWords.expired(when) : InvitationsWords.expires(when))
        } else {
            parts.append(InvitationsWords.neverExpires)
        }
        parts.append(InvitationsWords.created(Words.relative(invitation.createdAt, now: model.now)))
        return parts.joined(separator: " · ")
    }

    private func copy(_ link: String) {
        copyToPasteboard(link)
        app.shell.show(InvitationsWords.copied)
    }
}

extension AccessChoice {
    /// An invitation's access, as its row shows it.
    init(_ invitation: Invitation) {
        self.init()
        allLibraries = invitation.allLibraries
        libraryIds = invitation.libraryIds
        maxAge = invitation.maxAge
        maxAgeSystem = invitation.maxAgeSystem
        showLabels = invitation.showLabels
        hideLabels = invitation.hideLabels
    }
}

/// Puts `text` on the pasteboard.
func copyToPasteboard(_ text: String) {
    #if os(iOS)
    UIPasteboard.general.string = text
    #else
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(text, forType: .string)
    #endif
}

/// Making an invitation: how long it lasts, how many accounts it makes, a
/// note, and what they see; then its link, copied or shared.
struct NewInvitationView: View {
    @ObservedObject private var app: AppModel
    @StateObject private var model: NewInvitationModel

    init(app: AppModel) {
        self.app = app
        _model = StateObject(wrappedValue: NewInvitationModel(app: app))
    }

    var body: some View {
        AdminGate(app: app, lost: model.lost) {
            if let created = model.created { ready(created) } else { form }
        }
        .navigationTitle(model.created == nil ? InvitationsWords.new : InvitationsWords.readyTitle)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                if model.created == nil {
                    Button(InvitationsWords.createLink) { Task { await model.create() } }
                        .disabled(model.busy > 0)
                        .accessibilityIdentifier("newInvitation.create")
                } else {
                    Button(AdminWords.done) { app.shell.back() }
                }
            }
        }
        .task { await model.open() }
    }

    private var form: some View {
        Form {
            Section {
                Picker(InvitationsWords.expiresLabel, selection: $model.form.days) {
                    ForEach(NewInvitationModel.expiryDays, id: \.self) { days in
                        Text(days == 0 ? InvitationsWords.never : InvitationsWords.days(days)).tag(days)
                    }
                }
                Stepper(value: $model.form.uses, in: 1...NewInvitationModel.maxUses) {
                    LabeledContent(InvitationsWords.uses) { Text(DashboardWords.number(model.form.uses)) }
                }
                .accessibilityIdentifier("newInvitation.uses")
                TextField(InvitationsWords.note, text: $model.form.note, prompt: Text(InvitationsWords.noteHint))
                    .accessibilityIdentifier("newInvitation.note")
            } footer: {
                Text(InvitationsWords.intro)
            }
            AccessFields(access: $model.form.access, libraries: model.libraries, systems: model.ratingSystems,
                         readingSystems: model.readingSystems, labels: model.labels, tmdbKey: model.tmdbKey,
                         birthday: false)
            if let problem = model.problem {
                Section { Text(problem).foregroundStyle(.red).accessibilityIdentifier("newInvitation.problem") }
            }
        }
        .disabled(model.busy > 0)
    }

    private func ready(_ invitation: Invitation) -> some View {
        Form {
            Section {
                Text(InvitationsWords.readySend)
                if let link = model.link {
                    Text(link).font(.body.monospaced()).textSelection(.enabled)
                        .accessibilityIdentifier("newInvitation.link")
                    Button(InvitationsWords.copyLink, systemImage: "doc.on.doc") {
                        copyToPasteboard(link)
                        app.shell.show(InvitationsWords.copied)
                    }
                    ShareLink(item: link) { Label(InvitationsWords.share, systemImage: "square.and.arrow.up") }
                }
            } footer: {
                if let expires = invitation.expiresAt {
                    Text(InvitationsWords.readyExpires(Words.relative(expires)))
                }
            }
        }
    }
}
