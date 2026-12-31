struct ProbeZone<F> {
    bounds: (i32, i32),
    reads: Cell<usize>,
    convert: F,
}

impl<F> TimeZoneResolver for ProbeZone<F>
where
    F: Fn(CivilDateTime, usize) -> Result<LocalResolution, ResolveError>,
{
    fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
        Utc.local_at(instant)
    }

    fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
        let call = self.reads.get();
        self.reads.set(call + 1);
        (self.convert)(local, call)
    }

    fn offset_bounds(&self) -> (i32, i32) {
        self.bounds
    }
}
