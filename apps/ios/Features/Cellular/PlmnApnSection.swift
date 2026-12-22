import SwiftUI

struct PlmnApnSection: View {
    @Bindable var session: AppSession
    @Binding var errorMessage: String?
    @Binding var statusBanner: String?

    @State private var plmns: [PlmnNetwork] = []
    @State private var ussdCode = ""
    @State private var ussdResult: String?
    private var apns: [ApnProfile] {
        session.featureCache.apns?.apns ?? []
    }
    @State private var editingApn: ApnProfile?
    @State private var deleteTarget: ApnProfile?
    @State private var showNewApn = false
    @State private var isScanning = false
    @State private var isSelectingPlmn = false
    @State private var isSendingUssd = false
    @State private var isApnWorking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            CalmDisclosureSection("Network Scan & USSD") {
                plmnContent
                Divider()
                ussdContent
            }
            CalmDisclosureSection("APN Profiles", summary: activeApnSummary, defaultExpanded: false) { apnContent }
        }
        .task(id: session.reloadGeneration) { await loadApns() }
        .sheet(item: $editingApn) { apn in ApnEditorSheet(existing: apn) { req in Task { await saveApn(req) } } }
        .sheet(isPresented: $showNewApn) { ApnEditorSheet(existing: nil) { req in Task { await saveApn(req) } } }
        .alert(
            "Delete APN Profile?",
            isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } })
        ) {
            Button("Delete", role: .destructive) {
                if let target = deleteTarget {
                    Task { await deleteApn(target) }
                }
            }
            Button("Cancel", role: .cancel) { deleteTarget = nil }
        } message: {
            Text("Delete \"\(deleteTarget?.name ?? "APN")\" (\(deleteTarget?.apn ?? ""))?")
        }
    }

    private var activeApnSummary: String {
        if let active = apns.first(where: \.active) { return active.name }
        return apns.isEmpty ? "None" : "\(apns.count) saved"
    }

    private var plmnContent: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack(spacing: DesignTokens.Spacing.xs) {
                Text("PLMN Scan").font(DesignTokens.Typography.body.weight(.semibold))
                Spacer()
                if isScanning || isSelectingPlmn { ProgressView().controlSize(.small) }
                CalmActionButton("Auto", role: .secondary, fullWidth: false) {
                    Task { await selectPlmnAuto() }
                }
                .disabled(isScanning || isSelectingPlmn)
                .accessibilityLabel("Auto carrier selection")
                CalmActionButton(isScanning ? "Scanning..." : "Scan", role: .secondary, fullWidth: false) {
                    Task { await runPlmnScan() }
                }
                .disabled(isScanning || isSelectingPlmn)
            }
            if plmns.isEmpty {
                CalmEmptyStateRow(icon: "antenna.radiowaves.left.and.right", message: "Tap Scan to query visible LTE/NR networks.")
            } else {
                ForEach(plmns) { net in
                    let isForbidden = net.status.lowercased() == "forbidden"
                    let isCurrent = net.status.lowercased() == "current"
                    Divider()
                    HStack(alignment: .center, spacing: DesignTokens.Spacing.sm) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(net.operatorLong) (\(net.rat))")
                                .font(DesignTokens.Typography.body.weight(.medium))
                                .foregroundStyle(DesignTokens.Colors.inkPrimary)
                            Text("\(net.mccMnc) · \(net.status.capitalized)")
                                .font(DesignTokens.Typography.monoData)
                                .foregroundStyle(DesignTokens.Colors.inkMuted)
                        }
                        Spacer()
                        if isCurrent {
                            StatusPill("Current", tone: .good)
                        } else if isForbidden {
                            StatusPill("Forbidden", tone: .bad)
                        } else {
                            CalmActionButton("Select", role: .secondary, fullWidth: false) {
                                Task { await selectPlmnManual(net) }
                            }
                            .disabled(isScanning || isSelectingPlmn)
                            .accessibilityLabel("Select carrier \(net.operatorLong)")
                        }
                    }
                }
            }
        }
    }

    private var ussdContent: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            Text("USSD Query").font(DesignTokens.Typography.body.weight(.semibold))
            HStack(spacing: DesignTokens.Spacing.sm) {
                TextField("*123#", text: $ussdCode).font(DesignTokens.Typography.monoData).calmInputStyle().accessibilityLabel("USSD code")
                CalmActionButton("Send", role: .primary, fullWidth: false) { Task { await sendUssd() } }
                    .disabled(isSendingUssd || ussdCode.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
            if let ussdResult {
                Text(ussdResult).font(DesignTokens.Typography.monoData).foregroundStyle(DesignTokens.Colors.inkPrimary)
            }
        }
    }

    private var apnContent: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Spacing.sm) {
            HStack {
                if isApnWorking { ProgressView().controlSize(.small) }
                Spacer()
                CalmActionButton("Add APN", role: .secondary, fullWidth: false) { showNewApn = true }
                    .disabled(isApnWorking)
            }
            if session.featureCache.apns == nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Loading APN profiles…").font(DesignTokens.Typography.label).foregroundStyle(DesignTokens.Colors.inkMuted)
                }
            } else if apns.isEmpty {
                Divider()
                CalmEmptyStateRow(icon: "network", message: "No APN profiles configured.")
            } else {
                ForEach(apns) { apn in
                    Divider()
                    VStack(alignment: .leading, spacing: 6) {
                        Button { editingApn = apn } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(apn.name).font(DesignTokens.Typography.body.weight(.medium)).foregroundStyle(DesignTokens.Colors.inkPrimary)
                                    Text("\(apn.apn) · \(apn.protocolName) · MTU \(apn.mtu.map(String.init) ?? "--")")
                                        .font(DesignTokens.Typography.monoData)
                                        .foregroundStyle(DesignTokens.Colors.inkMuted)
                                }
                                Spacer()
                                if apn.active { StatusPill("Active", tone: .good) }
                                Image(systemName: "chevron.right").foregroundStyle(DesignTokens.Colors.inkMuted).accessibilityHidden(true)
                            }
                            .frame(minHeight: DesignTokens.Spacing.minTouchTarget).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)

                        HStack(spacing: DesignTokens.Spacing.sm) {
                            if !apn.active {
                                CalmActionButton("Set Active", role: .secondary, fullWidth: false) {
                                    Task { await setActiveApn(apn) }
                                }
                                .disabled(isApnWorking)
                            }
                            Spacer()
                            Button(role: .destructive) {
                                deleteTarget = apn
                            } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(CalmActionButtonStyle(role: .destructive, fullWidth: false))
                            .disabled(isApnWorking)
                            .accessibilityLabel("Delete APN \(apn.name)")
                        }
                    }
                }
            }
        }
    }

    private func loadApns() async {
        await performAction(onError: { errorMessage = $0 }) {
            session.featureCache.apns = try await session.client.fetchApns()
        }
    }

    private func runPlmnScan() async {
        await performAction(busy: { isScanning = $0 }, onError: { errorMessage = $0 }) {
            plmns = try await session.client.plmnScan().networks
        }
    }

    private func selectPlmnAuto() async {
        await performAction(busy: { isSelectingPlmn = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.selectPlmn(PlmnSelectRequest(mode: .auto))
            statusBanner = "Carrier selection set to Auto (\(res.operatorName))"
            await session.refreshStatus()
        }
    }

    private func selectPlmnManual(_ net: PlmnNetwork) async {
        await performAction(busy: { isSelectingPlmn = $0 }, onError: { errorMessage = $0 }) {
            let res = try await session.client.selectPlmn(PlmnSelectRequest(mode: .manual, mccMnc: net.mccMnc, rat: net.rat))
            statusBanner = "Selected carrier \(res.operatorName) (\(res.mccMnc ?? net.mccMnc))"
            await session.refreshStatus()
        }
    }

    private func sendUssd() async {
        await performAction(busy: { isSendingUssd = $0 }, onError: { errorMessage = $0 }) {
            ussdResult = try await session.client.sendUssd(ussdCode).response
        }
    }

    private func saveApn(_ req: UpdateApnRequest) async {
        await performAction(busy: { isApnWorking = $0 }, onError: { errorMessage = $0 }) {
            session.featureCache.apns = try await session.client.saveApn(req)
            statusBanner = "APN saved"
        }
    }

    private func setActiveApn(_ apn: ApnProfile) async {
        let req = UpdateApnRequest(
            id: apn.id,
            name: apn.name,
            apn: apn.apn,
            protocolName: apn.protocolName,
            roamingProtocol: apn.roamingProtocol,
            type: apn.type,
            mtu: apn.mtu,
            user: apn.user,
            password: nil,
            authType: apn.authType,
            proxy: apn.proxy,
            port: apn.port,
            mcc: apn.mcc,
            mnc: apn.mnc
        )
        await performAction(busy: { isApnWorking = $0 }, onError: { errorMessage = $0 }) {
            session.featureCache.apns = try await session.client.saveApn(req)
            statusBanner = "Active APN set to \(apn.name)"
        }
    }

    private func deleteApn(_ apn: ApnProfile) async {
        deleteTarget = nil
        await performAction(busy: { isApnWorking = $0 }, onError: { errorMessage = $0 }) {
            session.featureCache.apns = try await session.client.deleteApn(id: apn.id)
            statusBanner = "Deleted APN \(apn.name)"
        }
    }
}

private struct ApnEditorSheet: View {
    let existing: ApnProfile?
    let onSave: (UpdateApnRequest) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var name = ""
    @State private var apn = ""
    @State private var proto = "IPV4V6"
    @State private var roamingProto = "IPV4V6"
    @State private var apnType = "default,supl"
    @State private var mtuText = ""
    @State private var user = ""
    @State private var password = ""
    @State private var authType = -1
    @State private var proxy = ""
    @State private var portText = ""
    @State private var mcc = ""
    @State private var mnc = ""
    @State private var validationError: String?

    var body: some View {
        NavigationStack {
            Form {
                if let validationError {
                    Section {
                        Text(validationError)
                            .font(DesignTokens.Typography.label)
                            .foregroundStyle(DesignTokens.Colors.crimsonDanger)
                    }
                }
                Section("APN Identity") {
                    TextField("Name", text: $name).accessibilityLabel("APN profile name")
                    TextField("APN", text: $apn).textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityLabel("APN host string")
                    TextField("MCC (optional)", text: $mcc).keyboardType(.numberPad).accessibilityLabel("Mobile country code")
                    TextField("MNC (optional)", text: $mnc).keyboardType(.numberPad).accessibilityLabel("Mobile network code")
                }
                Section("Protocol & MTU") {
                    protocolPicker("Protocol", selection: $proto)
                    protocolPicker("Roaming Protocol", selection: $roamingProto)
                    TextField("Type", text: $apnType).textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityLabel("APN type")
                    TextField("MTU", text: $mtuText).keyboardType(.numberPad).accessibilityLabel("MTU size")
                }
                Section("Authentication (optional)") {
                    TextField("Username", text: $user).textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityLabel("APN username")
                    SecureField(
                        existing?.hasPassword == true ? "Password (saved, leave blank to keep)" : "Password",
                        text: $password
                    )
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .accessibilityLabel("APN password")
                    Picker("Auth Type", selection: $authType) {
                        Text("Unspecified").tag(-1)
                        Text("None (0)").tag(0)
                        Text("PAP (1)").tag(1)
                        Text("CHAP (2)").tag(2)
                        Text("PAP or CHAP (3)").tag(3)
                    }
                }
                Section("Proxy (optional)") {
                    TextField("Proxy Host", text: $proxy).textInputAutocapitalization(.never).autocorrectionDisabled().accessibilityLabel("APN proxy host")
                    TextField("Port (1-65535)", text: $portText).keyboardType(.numberPad).accessibilityLabel("APN proxy port")
                }
            }
            .navigationTitle(existing == nil ? "Add APN" : "Edit APN")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { saveTapped() }
                        .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || apn.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .onAppear {
                if let existing {
                    name = existing.name; apn = existing.apn; proto = existing.protocolName
                    roamingProto = existing.roamingProtocol; apnType = existing.type
                    mtuText = existing.mtu.map(String.init) ?? ""
                    user = existing.user ?? ""
                    authType = existing.authType ?? -1
                    proxy = existing.proxy ?? ""
                    portText = existing.port.map(String.init) ?? ""
                    mcc = existing.mcc ?? ""
                    mnc = existing.mnc ?? ""
                }
            }
        }
    }

    private func saveTapped() {
        validationError = nil
        let trimmedPort = portText.trimmingCharacters(in: .whitespacesAndNewlines)
        var parsedPort: Int?
        if !trimmedPort.isEmpty {
            guard let p = Int(trimmedPort), (1...65535).contains(p) else {
                validationError = "Proxy port must be between 1 and 65535."
                return
            }
            parsedPort = p
        }
        let nonEmpty: (String) -> String? = { raw in
            let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            return t.isEmpty ? nil : t
        }
        onSave(UpdateApnRequest(
            id: existing?.id,
            name: name.trimmingCharacters(in: .whitespacesAndNewlines),
            apn: apn.trimmingCharacters(in: .whitespacesAndNewlines),
            protocolName: proto,
            roamingProtocol: roamingProto,
            type: apnType.trimmingCharacters(in: .whitespacesAndNewlines),
            mtu: Int(mtuText),
            user: nonEmpty(user),
            password: password.isEmpty ? nil : password,
            authType: authType >= 0 ? authType : nil,
            proxy: nonEmpty(proxy),
            port: parsedPort,
            mcc: nonEmpty(mcc),
            mnc: nonEmpty(mnc)
        ))
        dismiss()
    }

    private func protocolPicker(_ title: String, selection: Binding<String>) -> some View {
        Picker(title, selection: selection) {
            Text("IPV4V6").tag("IPV4V6")
            Text("IP").tag("IP")
            Text("IPV6").tag("IPV6")
        }
    }
}
