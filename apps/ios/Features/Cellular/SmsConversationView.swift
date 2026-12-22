import SwiftUI

struct SmsConversationView: View {
    @Bindable var session: AppSession
    @State var thread: SmsThread
    let onRefresh: () -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @State private var replyBody = ""
    @State private var selectedSlot: Int = 1
    @State private var didInitSlot = false
    @State private var copiedOtpBanner: String?
    @State private var errorMessage: String?
    @State private var isSending = false
    @State private var deleteMessageTarget: SmsMessage?

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 12) {
                            if let errorMessage {
                                ErrorBanner(errorMessage) { self.errorMessage = nil }
                            }
                            if let copiedOtpBanner {
                                StatusBanner(copiedOtpBanner) { self.copiedOtpBanner = nil }
                            }

                            ForEach(thread.messages) { msg in
                                SmsMessageBubbleRow(
                                    message: msg,
                                    onCopyOtp: { code in
                                        QrImageDecoder.copyToPasteboard(code)
                                        copiedOtpBanner = "Copied verification code \(code)"
                                    },
                                    onCopyBody: { body in
                                        QrImageDecoder.copyToPasteboard(body)
                                        copiedOtpBanner = "Message copied"
                                    },
                                    onRequestDelete: {
                                        deleteMessageTarget = msg
                                    }
                                )
                                .id(msg.id)
                            }
                        }
                        .padding(DesignTokens.Spacing.md)
                    }
                    .onAppear { scrollToLatest(proxy: proxy, animated: false) }
                    .onChange(of: thread.messages.count) { _, _ in
                        scrollToLatest(proxy: proxy, animated: !reduceMotion)
                    }
                }

                Divider()
                composerBar
            }
            .background(DesignTokens.Colors.porcelainGround)
            .scrollDismissesKeyboard(.interactively)
            .navigationTitle(thread.address)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                        .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Menu {
                        Picker("Reply SIM Slot", selection: $selectedSlot) {
                            Text("Slot 1 (eSIM)").tag(1)
                            Text("Slot 0 (Physical)").tag(0)
                        }
                    } label: {
                        Text("Slot \(selectedSlot)")
                            .font(DesignTokens.Typography.numericLabel)
                    }
                    .accessibilityLabel("Reply from SIM slot \(selectedSlot)")
                }
            }
            .onAppear {
                if !didInitSlot {
                    selectedSlot = thread.messages.last?.slot ?? session.simSlot?.slot ?? 1
                    didInitSlot = true
                }
            }
            .alert("Delete Message?", isPresented: Binding(
                get: { deleteMessageTarget != nil },
                set: { if !$0 { deleteMessageTarget = nil } }
            )) {
                Button("Delete", role: .destructive) {
                    if let target = deleteMessageTarget {
                        Task { await deleteMessage(target) }
                    }
                }
                Button("Cancel", role: .cancel) { deleteMessageTarget = nil }
            } message: {
                Text("Remove this message from the router inbox?")
            }
            .task(id: thread.id) {
                if thread.unreadCount > 0 {
                    await markReadAndRefresh()
                }
            }
            .onChange(of: session.lastSmsEvent) { _, event in
                guard let event, event.message.threadId == thread.threadId else { return }
                Task { await markReadAndRefresh() }
            }
        }
    }

    private var composerBar: some View {
        let trimmed = replyBody.trimmingCharacters(in: .whitespacesAndNewlines)
        let metrics = SmsSegmentMetrics.measure(replyBody)
        return VStack(alignment: .trailing, spacing: 6) {
            if replyBody.count > 120 {
                Text("\(metrics.remainingInSegment) chars left · \(metrics.segmentCount) msg")
                    .font(DesignTokens.Typography.numericLabel)
                    .foregroundStyle(DesignTokens.Colors.inkMuted)
            }
            HStack(alignment: .bottom, spacing: DesignTokens.Spacing.sm) {
                TextField("Text Message", text: $replyBody, axis: .vertical)
                    .lineLimit(1...5)
                    .font(DesignTokens.Typography.body)
                    .foregroundStyle(DesignTokens.Colors.inkPrimary)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                    .background(DesignTokens.Colors.porcelainGround)
                    .overlay(
                        RoundedRectangle(cornerRadius: 22, style: .continuous)
                            .strokeBorder(DesignTokens.Colors.hairlineBorder, lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
                    .accessibilityLabel("Text message")

                Button {
                    Task { await sendReply() }
                } label: {
                    Image(systemName: isSending ? "hourglass" : "arrow.up")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(Color.white)
                        .frame(width: 34, height: 34)
                        .background(
                            trimmed.isEmpty || isSending
                                ? DesignTokens.Colors.inkMuted.opacity(0.35)
                                : DesignTokens.Colors.cobaltBright,
                            in: Circle()
                        )
                        .frame(minWidth: DesignTokens.Spacing.minTouchTarget, minHeight: DesignTokens.Spacing.minTouchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(isSending || trimmed.isEmpty)
                .accessibilityLabel("Send message")
            }
        }
        .padding(.horizontal, DesignTokens.Spacing.md)
        .padding(.vertical, 10)
        .background(DesignTokens.Colors.cardSurface)
    }

    private func scrollToLatest(proxy: ScrollViewProxy, animated: Bool) {
        guard let lastId = thread.messages.last?.id else { return }
        if animated {
            withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(lastId, anchor: .bottom) }
        } else {
            proxy.scrollTo(lastId, anchor: .bottom)
        }
    }

    private func markReadAndRefresh() async {
        let unreadIds = Set(thread.messages.filter(\.unread).map(\.id))
        do {
            let res = try await session.client.markSmsRead(threadId: thread.threadId)
            if let updated = res.threads.first(where: { $0.threadId == thread.threadId }) {
                let localIds = Set(thread.messages.map(\.id))
                let serverIds = Set(updated.messages.map(\.id))
                if localIds == serverIds {
                    thread = updated
                } else {
                    for idx in thread.messages.indices where unreadIds.contains(thread.messages[idx].id) {
                        thread.messages[idx].unread = false
                    }
                    thread.unreadCount = thread.messages.filter(\.unread).count
                    await reloadThread()
                    return
                }
            }
            onRefresh()
        } catch {
            await reloadThread()
        }
    }

    private func reloadThread() async {
        do {
            let res = try await session.client.fetchSmsThreads()
            if let updated = res.threads.first(where: { $0.threadId == thread.threadId }) {
                thread = updated
            }
            onRefresh()
        } catch {
            onRefresh()
        }
    }

    private func sendReply() async {
        let outgoingText = replyBody.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !outgoingText.isEmpty else { return }
        isSending = true
        defer { isSending = false }
        do {
            _ = try await session.client.sendSms(
                SendSmsRequest(recipient: thread.address, body: outgoingText, slot: selectedSlot)
            )
            replyBody = ""
            await reloadThread()
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }

    private func deleteMessage(_ msg: SmsMessage) async {
        deleteMessageTarget = nil
        do {
            _ = try await session.client.deleteSms(threadId: msg.threadId, messageId: msg.id)
            if thread.messages.count <= 1 {
                onRefresh()
                dismiss()
            } else {
                await reloadThread()
            }
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }
}

private struct SmsMessageBubbleRow: View {
    let message: SmsMessage
    let onCopyOtp: (String) -> Void
    let onCopyBody: (String) -> Void
    let onRequestDelete: () -> Void

    private var isOutgoing: Bool { message.direction == "outbound" }

    private var bubbleShape: UnevenRoundedRectangle {
        UnevenRoundedRectangle(
            topLeadingRadius: 18,
            bottomLeadingRadius: isOutgoing ? 18 : 4,
            bottomTrailingRadius: isOutgoing ? 4 : 18,
            topTrailingRadius: 18,
            style: .continuous
        )
    }

    var body: some View {
        VStack(alignment: isOutgoing ? .trailing : .leading, spacing: 6) {
            HStack {
                if isOutgoing { Spacer(minLength: 48) }
                VStack(alignment: .leading, spacing: 8) {
                    Text(message.body)
                        .font(DesignTokens.Typography.body)
                        .foregroundStyle(isOutgoing ? Color.white : DesignTokens.Colors.inkPrimary)
                        .textSelection(.enabled)

                    if let otp = message.otpCode {
                        Button {
                            onCopyOtp(otp)
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: "doc.on.doc")
                                    .font(DesignTokens.Typography.label.weight(.semibold))
                                    .accessibilityHidden(true)
                                Text("Copy OTP \(otp)")
                                    .font(DesignTokens.Typography.numericLabel.weight(.semibold))
                            }
                            .foregroundStyle(isOutgoing ? Color.white : DesignTokens.Colors.emeraldHealthy)
                            .padding(.horizontal, 12)
                            .frame(minHeight: DesignTokens.Spacing.minTouchTarget)
                            .background(
                                isOutgoing ? Color.white.opacity(0.2) : DesignTokens.Colors.emeraldSoft,
                                in: Capsule()
                            )
                            .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(
                    isOutgoing ? DesignTokens.Colors.cobaltBright : DesignTokens.Colors.secondarySurface,
                    in: bubbleShape
                )
                .contextMenu {
                    Button("Copy Message", systemImage: "doc.on.doc") {
                        onCopyBody(message.body)
                    }
                    if let otp = message.otpCode {
                        Button("Copy Code \(otp)", systemImage: "number") {
                            onCopyOtp(otp)
                        }
                    }
                    Divider()
                    Button("Delete Message", systemImage: "trash", role: .destructive) {
                        onRequestDelete()
                    }
                }
                if !isOutgoing { Spacer(minLength: 48) }
            }

            HStack(spacing: 6) {
                Text(message.timestamp.formatted(date: .omitted, time: .shortened))
                if isOutgoing {
                    Text("· \(deliveryLabel(message.deliveryStatus))")
                        .foregroundStyle(
                            message.deliveryStatus == .failed
                                ? DesignTokens.Colors.crimsonDanger
                                : DesignTokens.Colors.inkMuted
                        )
                }
            }
            .font(DesignTokens.Typography.numericLabel)
            .foregroundStyle(DesignTokens.Colors.inkMuted)
            .padding(.horizontal, 4)
        }
        .frame(maxWidth: .infinity, alignment: isOutgoing ? .trailing : .leading)
    }

    private func deliveryLabel(_ status: SmsDeliveryStatus) -> String {
        switch status {
        case .delivered: "Delivered"
        case .sent: "Sent"
        case .queued: "Sending"
        case .failed: "Not Delivered"
        case .received: "Received"
        default: status.rawValue.capitalized
        }
    }
}

struct SmsComposeSheet: View {
    @Bindable var session: AppSession
    let onSent: () -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var recipient = ""
    @State private var bodyText = ""
    @State private var slot = 1
    @State private var didInitSlot = false
    @State private var errorMessage: String?
    @State private var isSending = false

    var body: some View {
        let metrics = SmsSegmentMetrics.measure(bodyText)
        NavigationStack {
            Form {
                if let errorMessage {
                    Section { ErrorBanner(errorMessage) { self.errorMessage = nil } }
                }
                Section("To") {
                    TextField("+15550100100", text: $recipient)
                        .keyboardType(.phonePad)
                        .accessibilityLabel("Recipient phone number")
                }
                Section("Message") {
                    TextField("Text Message", text: $bodyText, axis: .vertical)
                        .lineLimit(3...6)
                        .accessibilityLabel("Message body")
                    if bodyText.count > 120 {
                        Text("\(metrics.remainingInSegment) chars left · \(metrics.segmentCount) segment(s)")
                            .font(DesignTokens.Typography.numericLabel)
                            .foregroundStyle(DesignTokens.Colors.inkMuted)
                    }
                }
                Section("SIM Line") {
                    Picker("Send From", selection: $slot) {
                        Text("Built-in eSIM (Slot 1)").tag(1)
                        Text("Physical SIM (Slot 0)").tag(0)
                    }
                }
            }
            .onAppear {
                if !didInitSlot {
                    slot = session.simSlot?.slot ?? session.status.simSlot
                    didInitSlot = true
                }
            }
            .navigationTitle("New Message")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Send") {
                        Task { await sendCompose() }
                    }
                    .disabled(isSending || recipient.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || bodyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
    }

    private func sendCompose() async {
        isSending = true
        defer { isSending = false }
        do {
            _ = try await session.client.sendSms(
                SendSmsRequest(
                    recipient: recipient.trimmingCharacters(in: .whitespacesAndNewlines),
                    body: bodyText.trimmingCharacters(in: .whitespacesAndNewlines),
                    slot: slot
                )
            )
            onSent()
            dismiss()
        } catch {
            errorMessage = Formatters.errorText(error)
        }
    }
}
