import SwiftUI

// Twin of Android ui/CallPersonalizeCard.kt (desktop CallPersonalizeCard): speaking-ring colour + built-in entrance sound,
// `PATCH /v1/me/personalization`. iOS has no entrance-sound player yet (call-audio: not ported), so picking one saves the choice
// for everyone else to hear without a preview here. A custom uploaded sound is desktop-only for now.
// iOS: written blind — not compiled.

struct CallPersonalizeCard: View {
    private static let sounds: [(String, String)] = [("bubble-pop", "Bubble pop"), ("sonar-ping", "Sonar ping"), ("tide-chime", "Tide chime"), ("glass-drop", "Glass drop"), ("kelp-pluck", "Kelp pluck"), ("wave-swell", "Wave swell"), ("deep-bell", "Deep bell"), ("coral-arp", "Coral arpeggio"), ("lantern-twinkle", "Lantern twinkle"), ("soft-knock", "Soft knock")]
    @State private var ring: String?
    @State private var sound: String?
    @State private var loaded = false
    @State private var custom = ""
    @State private var customErr: String?
    @State private var note: String?
    @State private var editing = false
    @ObservedObject private var settings = SettingStore.shared
    private var me: String { Core.shared.me ?? "" }

    var body: some View {
        let ringLabel = ring == nil ? "Default" : (CallPersonalization.presets.first { $0.1 == ring }?.0 ?? "Custom \(ring ?? "")")
        let soundLabel = sound == nil ? "None" : (sound!.hasPrefix("custom:") ? "Custom" : (Self.sounds.first { $0.0 == sound }?.1 ?? sound!))
        VStack(alignment: .leading, spacing: 8) {
            SdCard(title: "Calls", info: "Others in a call see your ring colour and hear your entrance sound.") {
                SdRow(title: "Speaking ring", value: ringLabel, icon: .mic, first: true, stacked: true) {
                    VStack(alignment: .leading, spacing: 10) {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 48), spacing: 10)], alignment: .leading, spacing: 10) {
                            ForEach([("Default", nil as String?)] + CallPersonalization.presets.map { ($0.0, Optional($0.1)) }, id: \.0) { label, hex in
                                Circle().fill(CallPersonalization.resolve(hex)).frame(width: 44, height: 44)
                                    .overlay(Circle().strokeBorder(ring == hex ? Cl.Colors.text : Color.white.opacity(0.2), lineWidth: ring == hex ? 3 : 1))
                                    .accessibilityLabel("Speaking ring: \(label)").accessibilityAddTraits(ring == hex ? .isSelected : [])
                                    .onTapGesture { guard loaded else { return }; customErr = nil; save(["ring_color": hex as Any? ?? NSNull()], "Speaking ring: \(label)") { ring = hex; custom = hex ?? "" } }
                            }
                        }
                        ClInput(text: $custom, label: "Custom ring colour", placeholder: "#25e0c8", error: customErr)
                        ClButton("Use this colour", variant: .ghost, size: .sm, enabled: loaded && !custom.isEmpty && custom != ring) {
                            let c = custom.trimmingCharacters(in: .whitespaces).lowercased()
                            if !CallPersonalization.isRingHex(c) { customErr = "Use a colour like #25e0c8." }
                            else if !CallPersonalization.isReadable(c) { customErr = "That one is too dark to see against the dark background. Try a brighter shade." }
                            else { save(["ring_color": c], "Speaking ring: \(c)") { ring = c } }
                        }
                    }
                }
                SdRow(title: "Entrance sound", value: soundLabel, icon: .volume, stacked: true) {
                    VStack(spacing: 2) {
                        ForEach([("", "None")] + Self.sounds, id: \.0) { id, label in
                            let value: String? = id.isEmpty ? nil : id
                            HStack { ClText(label, Cl.Roles.body, color: sound == value ? Cl.Colors.lume : Cl.Colors.text); Spacer(); if sound == value { ClIconView(icon: .check, size: 16, color: Cl.Colors.lume) } }
                                .padding(.horizontal, 12).frame(minHeight: 48).background(sound == value ? Cl.Colors.lume.opacity(0.10) : Color.clear, in: RoundedRectangle(cornerRadius: 10))
                                .contentShape(Rectangle())
                                .onTapGesture { guard loaded else { return }; save(["entrance_sound": value as Any? ?? NSNull()], "Entrance sound: \(label)") { sound = value } }
                                .accessibilityAddTraits(sound == value ? .isSelected : [])
                        }
                        let own = Core.shared.engine.ownEntranceSound()
                        HStack { VStack(alignment: .leading) { ClText(own != nil || sound?.hasPrefix("custom:") == true ? "Custom" : "Custom…", Cl.Roles.body, color: sound?.hasPrefix("custom:") == true ? Cl.Colors.lume : Cl.Colors.text)
                            ClText(own.map { "Your own sound, \(String(format: "%.1f", Double($0.durationMs) / 1000)) s" } ?? "Upload your own, up to 2.5 s", Cl.Roles.caption, tone: .tertiary) }; Spacer() }
                            .padding(.horizontal, 12).frame(minHeight: 48).contentShape(Rectangle())
                            .onTapGesture { guard loaded else { return }
                                if let own { save(["entrance_sound": "custom:\(own.id)"], "Entrance sound: your custom sound") { sound = "custom:\(own.id)" } } else { editing = true } }
                        if sound?.hasPrefix("custom:") == true { ClButton(own == nil ? "Choose a file" : "Replace", variant: .ghost, size: .sm) { editing = true } }
                    }
                }
                // ios-profile item 9: the listener switch lives here, as on Android (it was in a separate "Calls on this device" card).
                SdRow(title: "Hear others’ entrance sounds", icon: .volume) { ClToggle(isOn: settings.bool("call.play_entrance_sounds", true)) }
            }
            if let note { ClText(note, Cl.Roles.caption, tone: .tertiary) }
        }
        .sheet(isPresented: $editing) { ClPopupHost { CustomEntranceSheet(userId: me, onDone: { note = $0; sound = CallPersonalization.shared.entry(me).sound }, onError: { note = $0 }) } }
        .task {
            if let o = try? await apiObj("GET", "/personalization?ids=\(me)", nil), let m = o[me] as? [String: Any] {
                ring = (m["ring_color"] as? String).flatMap { $0.isEmpty ? nil : $0 }; sound = (m["entrance_sound"] as? String).flatMap { $0.isEmpty ? nil : $0 }; custom = ring ?? ""
            }
            loaded = true
        }
    }

    private func save(_ patch: [String: Any], _ said: String, apply: @escaping () -> Void) {
        Task {
            note = nil
            do { _ = try await apiObj("PATCH", "/me/personalization", patch); apply(); note = said; CallPersonalization.shared.setOwnLocal(me, ring: ring, sound: sound) }
            catch { note = "Could not save that. Check your connection and try again." }
        }
    }
}
