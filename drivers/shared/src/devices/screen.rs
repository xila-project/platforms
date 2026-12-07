use device::screen::{Area, Point};
use io_error::{Kind, Result};

/// Check that an area has ordered corners inside a screen.
pub fn check_area(area: &Area, resolution: &Point) -> Result<()> {
    let (start, end) = (area.get_point_1(), area.get_point_2());
    let inside = |point: Point| {
        (0..resolution.get_x()).contains(&point.get_x())
            && (0..resolution.get_y()).contains(&point.get_y())
    };
    if inside(start) && inside(end) && start.get_x() <= end.get_x() && start.get_y() <= end.get_y()
    {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}
