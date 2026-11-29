import LiveKit

/// Security audit A12 (IOS-01): the LiveKit SDK's default `OSLogger` writes connect URLs, room and participant ids and ICE / SDP details to the system log in
/// EVERY build, where Console / sysdiagnose can read them. Release turns it off; Debug keeps the SDK's normal logging for development.
enum CallLogging {
    static func configure() {
        #if !DEBUG
        LiveKitSDK.disableLogging()
        #endif
    }
}
