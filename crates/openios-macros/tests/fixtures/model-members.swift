@Transient private var _$backingData: any SwiftData.BackingData<Item> = Item.createBackingData()

var persistentBackingData: any SwiftData.BackingData<Item> {
    get { _$backingData }
    set { _$backingData = newValue }
}

static var schemaMetadata: [SwiftData.Schema.PropertyMetadata] {
    return [
        SwiftData.Schema.PropertyMetadata(name: "title", keypath: \Item.title, defaultValue: ("") as String, metadata: nil),
        SwiftData.Schema.PropertyMetadata(name: "n", keypath: \Item.n, defaultValue: (0) as Int, metadata: SwiftData.Schema.Attribute(.unique)),
        SwiftData.Schema.PropertyMetadata(name: "d", keypath: \Item.d, defaultValue: nil, metadata: nil)
    ]
}

required init(backingData: any SwiftData.BackingData<Item>) {
    _title = _SwiftDataNoType()
    _n = _SwiftDataNoType()
    _d = _SwiftDataNoType()
    self.persistentBackingData = backingData
}

@Transient private let _$observationRegistrar = Observation.ObservationRegistrar()

struct _SwiftDataNoType {
    enum Key { case title, n, d }
}