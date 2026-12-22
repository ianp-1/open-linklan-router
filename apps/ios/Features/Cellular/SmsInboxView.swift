import SwiftUI

struct SmsInboxView: View {
    @Bindable var session: AppSession

    private var threads: [SmsThread] {
        get { session.featureCache.smsThreads?.threads ?? [] }
        nonmutating set {
            var current = session.featureCache.smsThreads ?? SmsThreadsResponse(totalUnread: 0, threads: [])
            current.threads = newValue
            current.totalUnread = newValue.reduce(0) { $0 + $1.unreadCount }
            session.featureCache.smsThreads = current
        }
    }
    private var totalUnread: Int {
        session.featureCache.smsThreads?.totalUnread ?? 0
    }
    @State private var searchQuery = ""
    @State private var selectedThread: SmsThread?
    @State private var showCompose = false
    @State private var showForwarding = false
    @State private var deleteTarget: SmsThread?
    @State private var copiedOtpBanner: String?
    @State private var errorMessage: String?

    private var filteredThreads: [SmsThread] {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return threads }
        return threads.filter { thread in
            thread.address.lowercased().contains(q)
                || (thread.latestOtpCode?.lowercased().contains(q) ?? false)
                || thread.messages.contains { $0.body.lowercased().contains(q) }
        }
    }

    var body: some View {
        CalmScreenScroll(
            errorMessage: errorMessage,
            statusMessage: copiedOtpBanner,
            onRetry: { Task { await loadThreads() } },
            onDismissError: { errorMessage = nil },
            onDismissStatus: { copiedOtpBanner = nil },
            onRefresh: { await loadThreads() },
            dismissKeyboard: true
        ) {
            CalmCard {
                HStack(spacing: DesignTokens.Spacing.sm) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Messages").font(DesignTokens.Typography.sectionHeading)
                        Text(totalUnread > 0 ? "\(totalUnread) unread" : "Texts & verification codes")
                            .font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                    Spacer()
                    CalmActionButton("Forwarding", systemImage: "bell.badge", role: .secondary, fullWidth: false) { showForwarding = true }
                        .accessibilityIdentifier("sms.forwarding.button")
                    Button { showCompose = true } label: {
                        Image(systemName: "square.and.pencil")
                            .font(.body.weight(.semibold)).foregroundStyle(Color.white)
                            .frame(width: 36, height: 36)
                            .background(DesignTokens.Colors.cobaltBright, in: Circle())
                            .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("New message")
                    .accessibilityIdentifier("sms.compose.button")
                }
                CalmSearchField(placeholder: "Search messages", text: $searchQuery)
            }

            if session.featureCache.smsThreads == nil {
                CalmLoadingCard(title: "Messages")
            } else if filteredThreads.isEmpty {
                CalmCard {
                    CalmEmptyStateRow(
                        icon: "bubble.left.and.bubble.right",
                        message: threads.isEmpty ? "No conversations yet. Tap compose to send a text." : "No conversations match your search."
                    )
                }
            } else {
                CalmCard {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(filteredThreads.enumerated()), id: \.element.id) { index, thread in
                            if index > 0 { Divider().padding(.leading, 56) }
                            conversationRow(thread)
                        }
                    }
                }
            }
        }
        .task(id: session.reloadGeneration) { await loadThreads() }
        .onChange(of: session.pendingSmsThreadId) { _, threadId in
            openDeepLinkedThread(threadId)
        }
        .onChange(of: session.lastSmsEvent) { _, _ in
            Task { await loadThreads() }
        }
        .sheet(item: $selectedThread) { thread in
            SmsConversationView(session: session, thread: thread) {
                Task { await loadThreads() }
            }
        }
        .sheet(isPresented: $showCompose) {
            SmsComposeSheet(session: session) {
                Task { await loadThreads() }
            }
        }
        .sheet(isPresented: $showForwarding) {
            SmsForwardingSheet(session: session)
        }
        .alert("Delete Conversation?", isPresented: Binding(
            get: { deleteTarget != nil },
            set: { if !$0 { deleteTarget = nil } }
        )) {
            Button("Delete", role: .destructive) {
                if let target = deleteTarget {
                    Task { await deleteThread(target) }
                }
            }
            Button("Cancel", role: .cancel) { deleteTarget = nil }
        } message: {
            Text("Delete all messages with \(deleteTarget?.address ?? "this contact")?")
        }
        .sensoryFeedback(.warning, trigger: deleteTarget != nil)
    }

    private func conversationRow(_ thread: SmsThread) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Button {
                openThread(thread)
            } label: {
                HStack(alignment: .center, spacing: 12) {
                    ZStack(alignment: .leading) {
                        Circle()
                            .fill(thread.unreadCount > 0 ? DesignTokens.Colors.navActiveBg : DesignTokens.Colors.secondarySurface)
                            .frame(width: 42, height: 42)
                            .overlay(
                                Text(avatarText(for: thread.address))
                                    .font(DesignTokens.Typography.numericLabel.weight(.semibold))
                                    .foregroundStyle(
                                        thread.unreadCount > 0
                                            ? DesignTokens.Colors.cobaltText
                                            : DesignTokens.Colors.inkMuted
                                    )
                            )
                        if thread.unreadCount > 0 {
                            Circle()
                                .fill(DesignTokens.Colors.cobaltBright)
                                .frame(width: 9, height: 9)
                                .offset(x: -11)
                                .accessibilityLabel("\(thread.unreadCount) unread")
                        }
                    }
                    .padding(.leading, 8)

                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Text(thread.address)
                                .font(DesignTokens.Typography.body.weight(thread.unreadCount > 0 ? .semibold : .medium))
                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                                .lineLimit(1)
                            Spacer()
                            Text(thread.lastMessageAt.formatted(date: .omitted, time: .shortened))
                                .font(DesignTokens.Typography.numericLabel)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                            Image(systemName: "chevron.right")
                                .font(DesignTokens.Typography.label.weight(.semibold))
                                .foregroundStyle(DesignTokens.Colors.inkMuted.opacity(0.65))
                                .accessibilityHidden(true)
                        }

                        if let latest = thread.messages.last {
                            Text(latest.body)
                                .font(DesignTokens.Typography.label)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                        }
                    }
                }
                .frame(minHeight: 52)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if let otp = thread.latestOtpCode {
                Button {
                    QrImageDecoder.copyToPasteboard(otp)
                    copiedOtpBanner = "Copied verification code \(otp)"
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "doc.on.doc")
                            .font(DesignTokens.Typography.label.weight(.semibold))
                            .accessibilityHidden(true)
                        Text("Copy OTP \(otp)")
                            .font(DesignTokens.Typography.numericLabel.weight(.semibold))
                    }
                    .foregroundStyle(DesignTokens.Colors.emeraldHealthy)
                    .padding(.horizontal, 12)
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                    .background(DesignTokens.Colors.emeraldSoft, in: Capsule())
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .padding(.leading, 62)
            }
        }
        .padding(.vertical, 8)
        .contextMenu {
            if let otp = thread.latestOtpCode {
                Button("Copy OTP \(otp)", systemImage: "doc.on.doc") {
                    QrImageDecoder.copyToPasteboard(otp)
                    copiedOtpBanner = "Copied verification code \(otp)"
                }
            }
            Button("Delete Conversation", systemImage: "trash", role: .destructive) {
                deleteTarget = thread
            }
        }
    }

    private func avatarText(for address: String) -> String {
        let digits = address.filter(\.isNumber)
        if digits.count >= 2 { return String(digits.suffix(2)) }
        let letters = address.filter(\.isLetter)
        if let first = letters.first { return String(first).uppercased() }
        return "#"
    }

    private func loadThreads() async {
        do {
            session.featureCache.smsThreads = try await session.client.fetchSmsThreads()
            openDeepLinkedThread(session.pendingSmsThreadId)
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }

    private func openThread(_ thread: SmsThread) {
        let unreadIds = Set(thread.messages.filter(\.unread).map(\.id))
        let shouldMarkRead = !unreadIds.isEmpty
        if shouldMarkRead {
            optimisticallyMarkRead(unreadIds: unreadIds)
        }
        selectedThread = threads.first(where: { $0.threadId == thread.threadId }) ?? thread
        guard shouldMarkRead else { return }
        Task { await markThreadRead(thread.threadId, unreadIds: unreadIds) }
    }

    private func optimisticallyMarkRead(unreadIds: Set<String>) {
        guard !unreadIds.isEmpty, var updated = session.featureCache.smsThreads else { return }
        for tIdx in updated.threads.indices {
            for mIdx in updated.threads[tIdx].messages.indices where unreadIds.contains(updated.threads[tIdx].messages[mIdx].id) {
                updated.threads[tIdx].messages[mIdx].unread = false
            }
            updated.threads[tIdx].unreadCount = updated.threads[tIdx].messages.filter(\.unread).count
        }
        updated.totalUnread = updated.threads.reduce(0) { $0 + $1.unreadCount }
        session.featureCache.smsThreads = updated
    }

    private func markThreadRead(_ threadId: String, unreadIds: Set<String>) async {
        do {
            let res = try await session.client.markSmsRead(threadId: threadId)
            let localIds = Set(threads.flatMap { $0.messages.map(\.id) })
            let serverIds = Set(res.threads.flatMap { $0.messages.map(\.id) })
            if localIds == serverIds {
                session.featureCache.smsThreads = res
            } else {
                optimisticallyMarkRead(unreadIds: unreadIds)
                await loadThreads()
            }
        } catch {
            await loadThreads()
        }
    }

    private func openDeepLinkedThread(_ threadId: String?) {
        guard let threadId, !threadId.isEmpty else { return }
        if let exact = threads.first(where: { $0.threadId == threadId }) {
            openThread(exact)
            session.pendingSmsThreadId = nil
            return
        }
        if let index = Int(threadId), index >= 1, index <= threads.count {
            openThread(threads[index - 1])
            session.pendingSmsThreadId = nil
        }
    }

    private func deleteThread(_ thread: SmsThread) async {
        deleteTarget = nil
        do {
            _ = try await session.client.deleteSms(threadId: thread.threadId)
            await loadThreads()
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }
}
