//! The message types only the terrain uses, which the shared catalog (`av_api::msg`) does not provide. Per the architecture notes, a rare message goes in a `msgs` module of its own crate. Each one is either matched in the terrain's message handler or registered as a notification when the terrain initialises.

framework::message!(
    /// Runs erosion over the whole terrain using the message's data1 value with the flag set to false, then redisplays the whole city.
    pub Erosion = 0x470bd214 { data1: u32 }
);

framework::message!(
    /// Reconciles terrain edges with neighbouring cities. The same message can also be posted to the terrain again while a modal window is open.
    pub ReconcileEdges = 0x2a612643
);

framework::message!(
    /// The GetAltitude command, registered when the terrain initialises. It is a command message rather than a plain message.
    pub GetAltitudeCommand = 0x0c4a6af0
);
framework::message!(
    /// 0x0c4a6af1: the command "SetAltitude".
    pub SetAltitudeCommand = 0x0c4a6af1
);
framework::message!(
    /// 0x0c4a6af2: the command "GetCellAltitude".
    pub GetCellAltitudeCommand = 0x0c4a6af2
);
framework::message!(
    /// 0x0c4a6af3: the command "SetCellAltitude" (Shutdown removes it; Init never adds it).
    pub SetCellAltitudeCommand = 0x0c4a6af3
);
framework::message!(
    /// 0x0c4a6af4: the command "GetSeaLevel".
    pub GetSeaLevelCommand = 0x0c4a6af4
);
framework::message!(
    /// 0x0c4a6af5: the command "SetSeaLevel".
    pub SetSeaLevelCommand = 0x0c4a6af5
);
framework::message!(
    /// 0x0c4a6af6: the command "ApplyTerrainBrush".
    pub ApplyTerrainBrushCommand = 0x0c4a6af6
);
