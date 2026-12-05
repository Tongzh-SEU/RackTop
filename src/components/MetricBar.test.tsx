import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { MetricBar } from './MetricBar'

describe('MetricBar current-user marker', () => {
  it('does not render a marker when the current user has no usage', () => {
    const markup = renderToStaticMarkup(<MetricBar label="MEM" value={25} detail="10 / 40 GB" currentUserValue={0} currentUserDetail="0.0 GB" />)

    expect(markup).not.toContain('metric-bar__own-marker')
    expect(markup).not.toContain('metric-bar__own-label')
  })

  it('renders a positioned marker and capacity label for current-user usage', () => {
    const markup = renderToStaticMarkup(<MetricBar label="MEM" value={45} detail="18 / 40 GB" currentUserValue={25} currentUserDetail="10.0 GB" />)

    expect(markup).toContain('metric-bar__own-marker')
    expect(markup).toContain('--own-position:25%')
    expect(markup).toContain('你 10.0 GB')
  })

  it('hides user indicators when a positive sample rounds to zero at display precision', () => {
    for (const detail of ['0.0 GB', '0.0%']) {
      const markup = renderToStaticMarkup(<MetricBar label="MEM" value={30} currentUserValue={0.01} currentUserDetail={detail} />)
      expect(markup).not.toContain('metric-bar__own')
      expect(markup).not.toContain('当前用户')
      expect(markup).not.toContain('你 ')
    }
  })

  it('uses the cursor marker for current-user CPU utilization', () => {
    const markup = renderToStaticMarkup(<MetricBar label="CPU UTL" value={62} currentUserValue={18.5} currentUserDetail="18.5%" />)

    expect(markup).toContain('metric-bar__own-marker')
    expect(markup).toContain('--own-position:18.5%')
    expect(markup).toContain('你 18.5%')
    expect(markup).not.toContain('metric-bar__own"')
  })

  it('shows the CPU total at the same precision as the individual usage', () => {
    const markup = renderToStaticMarkup(<MetricBar label="CPU UTL" value={8.49} percentageDigits={1} currentUserValue={8.41} currentUserDetail="8.4%" />)
    expect(markup).toContain('CPU UTL 8.5%，当前用户 8.4%')
  })
})
