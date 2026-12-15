import { segmentSpot } from '../src/lib/onboarding';

describe('segmentSpot', () => {
  // A 4-segment filter, 308pt inside its border, 4pt padding: 75pt per segment.
  it('measures each segment from the start edge (right in Arabic)', () => {
    expect(segmentSpot(0, 308, 4, 4)).toEqual({ start: 4, width: 75 });
    expect(segmentSpot(1, 308, 4, 4)).toEqual({ start: 79, width: 75 });
    expect(segmentSpot(3, 308, 4, 4)).toEqual({ start: 229, width: 75 });
  });

  it('is empty before the control has been measured', () => {
    expect(segmentSpot(2, 0, 4, 4).width).toBe(0);
  });
});
